//! End-to-end loopback tests (`127.0.0.1:0`) for production HTTP/SSE/PCM adapters.

use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use super::*;
use crate::agent::{AgentError, ChatMessage, LlmClient, LlmEvent, LlmRequest, TokenUsage};
use crate::http_client::HttpClientConfig;
use crate::rag::{ChatChannel, MilvusHybridStore, RagError};
use crate::voice_bridge::{
    CancellationToken, CosyVoice2Bridge, PcmFormat, SpeakerPromptCache, SpeakerPromptFeatures,
    TtsError, VoiceprintEncoder,
};

struct CapturedRequest {
    method: String,
    path: String,
    headers: String,
    body: Vec<u8>,
}

fn read_http_request(stream: &mut TcpStream) -> CapturedRequest {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut request_line = String::new();
    reader.read_line(&mut request_line).unwrap();
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let path = parts.next().unwrap_or("").to_string();

    let mut headers = String::new();
    let mut content_len: usize = 0;
    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line).unwrap();
        if n == 0 {
            break;
        }
        if let Some(rest) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            content_len = rest.trim().parse().unwrap_or(0);
        }
        headers.push_str(&line);
        if line == "\r\n" || line == "\n" {
            break;
        }
    }

    let mut body = vec![0u8; content_len];
    if content_len > 0 {
        reader.read_exact(&mut body).unwrap();
    }
    CapturedRequest {
        method,
        path,
        headers,
        body,
    }
}

#[test]
fn openai_sse_streams_delta_tokens_usage_and_honors_hard_cancel() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();

    let server = thread::spawn(move || {
        // Request 1: full streaming SSE with delta tokens + usage + [DONE]
        let (mut sock, _) = listener.accept().unwrap();
        let req = read_http_request(&mut sock);
        assert_eq!(req.method, "POST");
        assert_eq!(req.path, "/v1/chat/completions");
        assert!(req
            .headers
            .to_ascii_lowercase()
            .contains("authorization: bearer sk-test-key"));
        let body_str = String::from_utf8_lossy(&req.body);
        assert!(body_str.contains("\"stream\":true"));
        assert!(body_str.contains("\"model\":\"qwen-plus\""));

        let sse_body = concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"你好\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"，世界！\"}}]}\n\n",
            "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":12,\"completion_tokens\":5}}\n\n",
            "data: [DONE]\n\n"
        );
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            sse_body.len(),
            sse_body
        );
        sock.write_all(resp.as_bytes()).unwrap();

        // Request 2: mid-stream hard cancellation
        let (mut sock2, _) = listener.accept().unwrap();
        let _ = read_http_request(&mut sock2);
        let sse_body2 = concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"第一段\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"第二段不应到达\"}}]}\n\n",
            "data: [DONE]\n\n"
        );
        let resp2 = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            sse_body2.len(),
            sse_body2
        );
        let _ = sock2.write_all(resp2.as_bytes());
    });

    let client = OpenAiSseLlmClient::new(OpenAiSseConfig {
        base_url: format!("http://{}", addr),
        api_key: String::from("sk-test-key"),
        default_model: String::from("qwen-plus"),
        http_config: HttpClientConfig::default(),
    });

    let llm_req = LlmRequest {
        model: String::from("qwen-plus"),
        messages: vec![ChatMessage::user("打个招呼")],
        tools: Vec::new(),
        temperature_tenths: 7,
        max_tokens: Some(128),
    };

    let mut tokens = Vec::new();
    let mut usage = TokenUsage::default();
    let mut saw_done = false;
    client
        .stream_completion(&llm_req, None, &mut |ev| match ev {
            LlmEvent::Token(t) => tokens.push(t),
            LlmEvent::Usage(u) => usage.accumulate(u),
            LlmEvent::Done => saw_done = true,
            LlmEvent::ToolCall(_) => {}
        })
        .unwrap();

    assert_eq!(tokens, vec!["你好", "，世界！"]);
    assert_eq!(usage.prompt_tokens, 12);
    assert_eq!(usage.completion_tokens, 5);
    assert!(saw_done);

    // Hard cancel after receiving first token
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_clone = Arc::clone(&cancel);
    let mut tokens2 = Vec::new();
    let err = client
        .stream_completion(&llm_req, Some(&cancel), &mut |ev| {
            if let LlmEvent::Token(t) = ev {
                tokens2.push(t);
                cancel_clone.store(true, Ordering::SeqCst);
            }
        })
        .unwrap_err();
    assert_eq!(err, AgentError::Cancelled);
    assert_eq!(tokens2, vec!["第一段"]);

    server.join().unwrap();
}

#[test]
fn cosyvoice2_http_streams_24k_pcm_and_fails_explicitly_without_fallback() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();

    // 40ms @ 24kHz mono s16le = 960 samples = 1920 bytes
    let pcm_expected: Vec<u8> = (0..960i16)
        .flat_map(|s| s.wrapping_mul(17).to_le_bytes())
        .collect();
    let pcm_server = pcm_expected.clone();

    let server = thread::spawn(move || {
        // 1. Valid 200 chunked 24kHz PCM stream
        let (mut sock, _) = listener.accept().unwrap();
        let req = read_http_request(&mut sock);
        assert_eq!(req.method, "POST");
        assert_eq!(req.path, "/tts");
        let req_body = String::from_utf8_lossy(&req.body);
        assert!(req_body.contains("\"voice_id\":\"chen-clone\""));
        assert!(req_body.contains("\"sample_rate\":24000"));
        sock.write_all(
            b"HTTP/1.1 200 OK\r\nContent-Type: audio/pcm\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
        )
        .unwrap();
        // Intentionally split on odd byte boundary (501 + remaining) to test carry alignment
        let part1 = &pcm_server[..501];
        let part2 = &pcm_server[501..];
        sock.write_all(format!("{:x}\r\n", part1.len()).as_bytes())
            .unwrap();
        sock.write_all(part1).unwrap();
        sock.write_all(b"\r\n").unwrap();
        sock.write_all(format!("{:x}\r\n", part2.len()).as_bytes())
            .unwrap();
        sock.write_all(part2).unwrap();
        sock.write_all(b"\r\n0\r\n\r\n").unwrap();

        // 2. HTTP 503 failure -> must surface TtsError::Unavailable
        let (mut sock503, _) = listener.accept().unwrap();
        let _ = read_http_request(&mut sock503);
        sock503
            .write_all(
                b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 14\r\nConnection: close\r\n\r\ngpu overloaded",
            )
            .unwrap();

        // 3. HTTP 200 empty body -> must surface TtsError::Unavailable
        let (mut sock_empty, _) = listener.accept().unwrap();
        let _ = read_http_request(&mut sock_empty);
        sock_empty
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .unwrap();
    });

    let client = CosyVoice2HttpClient::new(CosyVoice2HttpConfig {
        endpoint: format!("http://{}", addr),
        ..CosyVoice2HttpConfig::default()
    });
    let bridge = CosyVoice2Bridge::new(&client);
    let speaker = SpeakerPromptFeatures {
        voice_id: String::from("chen-clone"),
        minio_object_key: String::from("prompts/chen-clone.prompt.bin"),
        prompt_text: String::from("参考文本"),
        encoded_features: vec![1, 2, 3, 4],
    };
    let deltas = vec![String::from("你好，"), String::from("欢迎使用语音通话。")];
    let cancel = CancellationToken::new();

    // 1. Happy path
    let mut collected = Vec::new();
    let chunk_count = bridge
        .synthesize_stream(&speaker, &deltas, &cancel, &mut |chunk| {
            assert_eq!(chunk.sample_rate_hz, 24_000);
            assert_eq!(chunk.channels, 1);
            assert_eq!(chunk.format, PcmFormat::S16Le);
            assert_eq!(chunk.pcm_bytes.len() % 2, 0);
            collected.extend_from_slice(&chunk.pcm_bytes);
        })
        .unwrap();
    assert!(chunk_count >= 1);
    assert_eq!(collected, pcm_expected);

    // 2. 503 error -> explicit TtsError::Unavailable
    let err_503 = bridge
        .synthesize_stream(&speaker, &deltas, &cancel, &mut |_| {})
        .unwrap_err();
    assert!(
        matches!(err_503, TtsError::Unavailable(ref m) if m.contains("503")),
        "expected Unavailable(503), got {:?}",
        err_503
    );

    // 3. Empty stream -> explicit TtsError::Unavailable
    let err_empty = bridge
        .synthesize_stream(&speaker, &deltas, &cancel, &mut |_| {})
        .unwrap_err();
    assert!(
        matches!(err_empty, TtsError::Unavailable(ref m) if m.contains("empty PCM")),
        "expected Unavailable(empty PCM), got {:?}",
        err_empty
    );

    server.join().unwrap();

    // 4. Network error (connection refused after server exited) -> explicit TtsError::Unavailable
    let err_net = bridge
        .synthesize_stream(&speaker, &deltas, &cancel, &mut |_| {})
        .unwrap_err();
    assert!(
        matches!(err_net, TtsError::Unavailable(_)),
        "expected Unavailable on network error, got {:?}",
        err_net
    );
}

#[test]
fn milvus_http_hybrid_search_and_voice_channel_guard() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();

    let server = thread::spawn(move || {
        // 1. hybrid_search
        let (mut sock, _) = listener.accept().unwrap();
        let req = read_http_request(&mut sock);
        assert_eq!(req.method, "POST");
        assert_eq!(req.path, "/v2/vectordb/entities/hybrid_search");
        let body_str = String::from_utf8_lossy(&req.body);
        assert!(body_str.contains("\"collectionName\":\"kb_docs\""));
        assert!(body_str.contains("\"annsField\":\"dense_vector\""));
        assert!(body_str.contains("\"annsField\":\"sparse_vector\""));
        assert!(body_str.contains("\"strategy\":\"rrf\""));

        let resp_json = concat!(
            "{\"code\":0,\"data\":[{",
            "\"chunk_id\":\"doc1:p2:parent0:child0\",",
            "\"parent_id\":\"doc1:p2:parent0\",",
            "\"contextualized_text\":\"[上下文: 架构]\\nMilvus 混合检索\",",
            "\"raw_text\":\"Milvus 混合检索\",",
            "\"distance\":0.91,",
            "\"doc_id\":\"doc1\",",
            "\"doc_title\":\"架构手册\",",
            "\"page_number\":2,",
            "\"paragraph_start\":1,",
            "\"paragraph_end\":2,",
            "\"section_heading\":\"RAG\"",
            "}]}"
        );
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            resp_json.len(),
            resp_json
        );
        sock.write_all(resp.as_bytes()).unwrap();

        // 2. get_parents
        let (mut sock2, _) = listener.accept().unwrap();
        let req2 = read_http_request(&mut sock2);
        assert_eq!(req2.path, "/v2/vectordb/entities/get");
        let parent_json = concat!(
            "{\"code\":0,\"data\":[{",
            "\"parent_id\":\"doc1:p2:parent0\",",
            "\"doc_id\":\"doc1\",",
            "\"text\":\"完整父文档段落内容\",",
            "\"doc_title\":\"架构手册\",",
            "\"page_number\":2,",
            "\"paragraph_start\":1,",
            "\"paragraph_end\":2",
            "}]}"
        );
        let resp2 = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            parent_json.len(),
            parent_json
        );
        sock2.write_all(resp2.as_bytes()).unwrap();
    });

    let store = MilvusHttpHybridStore::new(MilvusHttpConfig {
        endpoint: format!("http://{}", addr),
        token: Some(String::from("root:Milvus")),
        ..MilvusHttpConfig::default()
    });

    let mut sparse = BTreeMap::new();
    sparse.insert(101u32, 2.5f32);

    // Voice channel is strictly rejected before hitting network.
    assert_eq!(
        store
            .hybrid_search(ChatChannel::Voice, "docs", &[0.5, 0.5], &sparse, 5, 60.0)
            .unwrap_err(),
        RagError::VoiceChannelForbidden
    );

    let hits = store
        .hybrid_search(ChatChannel::Text, "docs", &[0.5, 0.5], &sparse, 5, 60.0)
        .unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].chunk_id, "doc1:p2:parent0:child0");
    assert_eq!(hits[0].anchor.doc_title, "架构手册");
    assert_eq!(hits[0].anchor.page_number, 2);

    let parents = store
        .get_parents("docs", &[String::from("doc1:p2:parent0")])
        .unwrap();
    assert_eq!(
        parents.get("doc1:p2:parent0").unwrap().text,
        "完整父文档段落内容"
    );

    server.join().unwrap();
}

struct DummyEncoder;
impl VoiceprintEncoder for DummyEncoder {
    fn encode_prompt(
        &self,
        _voice_id: &str,
        reference_pcm_24k: &[u8],
        _prompt_text: &str,
    ) -> Result<Vec<u8>, TtsError> {
        Ok(reference_pcm_24k.to_vec())
    }
}

#[test]
fn minio_http_prompt_store_roundtrip_with_speaker_prompt_cache() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();

    let objects: Arc<Mutex<HashMap<String, Vec<u8>>>> = Arc::new(Mutex::new(HashMap::new()));
    let objects_srv = Arc::clone(&objects);

    let server = thread::spawn(move || {
        // Expect 3 requests: GET (404 miss) -> PUT (200 store) -> GET (200 warm hit on new cache)
        for _ in 0..3 {
            let (mut sock, _) = listener.accept().unwrap();
            let req = read_http_request(&mut sock);
            if req.method == "PUT" {
                objects_srv.lock().unwrap().insert(req.path.clone(), req.body);
                sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                    .unwrap();
            } else if req.method == "GET" {
                let maybe = objects_srv.lock().unwrap().get(&req.path).cloned();
                match maybe {
                    Some(data) => {
                        let head = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            data.len()
                        );
                        sock.write_all(head.as_bytes()).unwrap();
                        sock.write_all(&data).unwrap();
                    }
                    None => {
                        sock.write_all(
                            b"HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\nConnection: close\r\n\r\nnot found",
                        )
                        .unwrap();
                    }
                }
            }
        }
    });

    let minio = MinioHttpPromptStore::new(MinioHttpConfig {
        endpoint: format!("http://{}", addr),
        bucket: String::from("voice-prompts"),
        access_key: Some(String::from("minioadmin")),
        secret_key: Some(String::from("secret")),
        http_config: HttpClientConfig::default(),
    });
    let encoder = DummyEncoder;

    // First cache instance: GET miss -> encode -> PUT
    let cache1 = SpeakerPromptCache::new("speakers", &minio, &encoder);
    let feat1 = cache1
        .get_or_encode("alice", &[0x11, 0x22, 0x33, 0x44], "你好")
        .unwrap();
    assert_eq!(feat1.encoded_features, vec![0x11, 0x22, 0x33, 0x44]);

    // Second cache instance (empty RAM): GET hits MinIO warm object
    let cache2 = SpeakerPromptCache::new("speakers", &minio, &encoder);
    let feat2 = cache2.get_cached("alice", "你好").unwrap();
    assert_eq!(feat2.encoded_features, vec![0x11, 0x22, 0x33, 0x44]);

    server.join().unwrap();
}
