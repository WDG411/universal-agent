use super::*;

#[test]
fn clause_splitter_splits_first_clause_early_on_soft_and_hard_punctuation() {
    let mut splitter = ClauseSplitter::new();
    splitter.push_delta("好的，马上帮你查一下今天的天气情况。然后告诉你");

    // First clause uses min_chars=6, so "好的，" (3 chars) doesn't split yet,
    // wait: "好的，马上帮你查一下今天的天气情况。" hits '。' hard punct.
    let c1 = splitter.pop_ready().expect("first clause");
    assert_eq!(c1, "好的，马上帮你查一下今天的天气情况。");
    assert!(splitter.pop_ready().is_none());

    let tail = splitter.finish().expect("remaining tail");
    assert_eq!(tail, "然后告诉你");
    assert!(splitter.finish().is_none());
}

#[test]
fn clause_splitter_splits_first_clause_at_soft_punct_when_at_least_6_chars() {
    let mut splitter = ClauseSplitter::new();
    splitter.push_delta("今天北京晴天，最高气温二十五度。");

    // 7 chars including '，' triggers early first-clause flush for low TTFA.
    let c1 = splitter.pop_ready().expect("early soft-punct first clause");
    assert_eq!(c1, "今天北京晴天，");

    let c2 = splitter.pop_ready().expect("second hard-punct clause");
    assert_eq!(c2, "最高气温二十五度。");
}

#[test]
fn clause_splitter_respects_max_chars_without_punctuation() {
    let mut splitter = ClauseSplitter::new();
    splitter.push_delta("一二三四五六七八九十一二三四五六七八九十一二三四五六");

    // First clause max_chars = 24
    let c1 = splitter.pop_ready().expect("max_chars split");
    assert_eq!(c1.chars().count(), 24);
    assert_eq!(splitter.finish().as_deref(), Some("五六"));
}

#[test]
fn sse_line_parser_extracts_delta_and_error_events_across_chunks() {
    let mut parser = SseLineParser::new();
    let part1 = b"event: delta\ndata: {\"text\":\"\xE4\xBD\xA0";
    let part2 = b"\xE5\xA5\xBD\"}\n\nevent: error\r\ndata: {\"type\":\"error\",\"message\":\"rate limit\"}\r\n\r\n";

    assert!(parser.push_bytes(part1).is_empty());
    let events = parser.push_bytes(part2);
    assert_eq!(
        events,
        vec![
            SseChatEvent::Delta("你好".to_string()),
            SseChatEvent::Error("rate limit".to_string()),
        ]
    );
}

#[test]
fn sse_parsers_preserve_split_multibyte_utf8_characters_across_packets() {
    // '你' = [0xE4, 0xBD, 0xA0], '好' = [0xE5, 0xA5, 0xBD]
    // Split right in the middle of the 3-byte UTF-8 sequence for '你'
    let mut gw = SseLineParser::new();
    assert!(gw.push_bytes(b"event: delta\ndata: {\"text\":\"\xE4\xBD").is_empty());
    let gw_ev = gw.push_bytes(b"\xA0\xE5\xA5\xBD\"}\n\n");
    assert_eq!(gw_ev, vec![SseChatEvent::Delta("你好".to_string())]);

    let mut oa = OpenAiSseParser::new();
    assert!(oa
        .push_bytes(b"data: {\"choices\":[{\"delta\":{\"content\":\"\xE4\xBD")
        .is_empty());
    let oa_ev = oa.push_bytes(b"\xA0\xE5\xA5\xBD\"}}]}\n\n");
    assert_eq!(oa_ev, vec![SseChatEvent::Delta("你好".to_string())]);
}
