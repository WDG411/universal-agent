use super::*;

#[test]
fn normalize_voice_id_defaults_to_cosyvoice_my_voice() {
    assert_eq!(normalize_voice_id(""), "local:cosyvoice2:my_voice");
    assert_eq!(normalize_voice_id("   "), "local:cosyvoice2:my_voice");
    assert_eq!(
        normalize_voice_id(" local:cosyvoice2:speaker_a "),
        "local:cosyvoice2:speaker_a"
    );
}

#[test]
fn resolve_voice_route_distinguishes_cosyvoice2_and_edge_tts() {
    assert_eq!(
        resolve_voice_route("local:cosyvoice2:my_voice"),
        TtsVoiceRoute::CosyVoice2 {
            speaker: "my_voice".to_string()
        }
    );
    assert_eq!(
        resolve_voice_route("local:edge-tts:zh-CN-XiaoxiaoNeural"),
        TtsVoiceRoute::EdgeTts {
            voice: "zh-CN-XiaoxiaoNeural".to_string()
        }
    );
    assert_eq!(
        resolve_voice_route("zh-CN-YunxiNeural"),
        TtsVoiceRoute::EdgeTts {
            voice: "zh-CN-YunxiNeural".to_string()
        }
    );
    assert_eq!(resolve_voice_route("local:cosyvoice2:my_voice").format(), "pcm");
    assert_eq!(resolve_voice_route("zh-CN-YunxiNeural").format(), "mp3");
}

#[test]
fn clean_text_for_tts_strips_markdown_symbols_and_trims() {
    assert_eq!(
        clean_text_for_tts("  ### **你好**，`世界`~>|测试|  "),
        "你好，世界测试"
    );
    assert_eq!(clean_text_for_tts("***```###"), "");
}

#[test]
fn clean_token_for_tts_preserves_interword_spaces_for_bistream() {
    assert_eq!(clean_token_for_tts(" world"), " world");
    assert_eq!(clean_token_for_tts(" **hello** "), " hello ");
    assert_eq!(clean_token_for_tts(" "), " ");
    assert_eq!(clean_token_for_tts("***"), "");
}

#[test]
fn pcm_byte_decoder_handles_odd_chunk_boundaries_without_dropping_bytes() {
    let samples = [0x0102i16, -12345i16, 32767i16, -32768i16];
    let mut raw = Vec::new();
    for s in samples {
        raw.extend_from_slice(&s.to_le_bytes());
    }

    let mut dec = PcmByteDecoder::with_capacity(4);
    let mut out = Vec::new();
    // Split across odd byte lengths: 1, 2, 3, 2
    out.extend_from_slice(dec.decode_chunk(&raw[0..1]));
    out.extend_from_slice(dec.decode_chunk(&raw[1..3]));
    out.extend_from_slice(dec.decode_chunk(&raw[3..6]));
    out.extend_from_slice(dec.decode_chunk(&raw[6..8]));
    assert_eq!(out, samples);
}

struct VecSink(std::sync::Mutex<Vec<i16>>);
impl PcmAudioSink for VecSink {
    fn push_pcm24k(&self, samples: &[i16]) {
        self.0.lock().unwrap().extend_from_slice(samples);
    }
}

#[tokio::test]
async fn stream_bistream_receives_audio_produced_after_eof_without_premature_close() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
        // 1. Read init
        let init = ws.next().await.unwrap().unwrap();
        assert!(init.is_text());
        // 2. Read text + eof
        let mut saw_eof = false;
        while let Some(Ok(msg)) = ws.next().await {
            if let WsMessage::Text(t) = msg {
                if t.contains("\"eof\":true") {
                    saw_eof = true;
                    break;
                }
            } else if let WsMessage::Close(_) = msg {
                panic!("client sent premature WebSocket Close before receiving audio");
            }
        }
        assert!(saw_eof);
        // 3. Simulate CosyVoice2 decoding audio AFTER LLM eof
        tokio::time::sleep(std::time::Duration::from_millis(80)).await;
        let samples: [i16; 4] = [100, -200, 300, -400];
        let mut pcm = Vec::new();
        for s in samples {
            pcm.extend_from_slice(&s.to_le_bytes());
        }
        ws.send(WsMessage::Binary(pcm.into())).await.unwrap();
        ws.close(None).await.unwrap();
    });

    let client = TtsClient::new(
        reqwest::Client::new(),
        format!("http://{}", addr),
        String::new(),
    );
    let (tx, rx) = mpsc::channel(8);
    tx.send("你好世界".to_string()).await.unwrap();
    drop(tx);

    let sink = VecSink(std::sync::Mutex::new(Vec::new()));
    let cancel = CancellationToken::new();
    let first_audio_ms = Arc::new(AtomicU64::new(0));
    let turn_start = Instant::now();

    client
        .stream_bistream(
            "local:cosyvoice2:my_voice",
            1.0,
            rx,
            &sink,
            &cancel,
            turn_start,
            &first_audio_ms,
        )
        .await
        .unwrap();

    server.await.unwrap();
    assert_eq!(*sink.0.lock().unwrap(), vec![100, -200, 300, -400]);
    assert!(first_audio_ms.load(Ordering::Relaxed) >= 50);
}
