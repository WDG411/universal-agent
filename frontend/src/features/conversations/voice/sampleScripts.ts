export interface SampleReadingScript {
  id: string;
  label: string;
  durationHint: string;
  text: string;
}

export const SAMPLE_READING_SCRIPTS: readonly SampleReadingScript[] = [
  {
    id: 'daily',
    label: '日常自然',
    durationHint: '约 15–20 秒',
    text: '你好，今天天气挺不错的。平时工作学习遇到拿不准的问题，我喜欢先理清思路，再一步步把重点拆开来看。如果你也有想聊的话题，随时告诉我，我们可以一边讨论，一边把想法慢慢完善。',
  },
  {
    id: 'broadcast',
    label: '清晰播报',
    durationHint: '约 15–20 秒',
    text: '欢迎使用个人语音助手。在安静的环境中保持平稳的语速和自然的停顿，有助于模型更准确地捕捉你的音色特征与语调变化。完成这段朗读后，系统就会为你生成专属的语音复刻档案。',
  },
  {
    id: 'bilingual',
    label: '中英混读',
    durationHint: '约 15–20 秒',
    text: '这个项目的 Agent 流程会先做意图识别，再决定调用工具还是直接回复。如果开启了 Voice 模式，系统会把 Markdown 内容整理成适合朗读的口语文本，再通过 TTS 模型实时播报给你听。',
  },
] as const;
