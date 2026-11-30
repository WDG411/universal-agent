import { useState } from 'react';
import { ChevronDown, ChevronRight, Sparkles } from 'lucide-react';

interface ReasoningBlockProps {
  reasoning: string;
}

export function ReasoningBlock({ reasoning }: ReasoningBlockProps) {
  const [expanded, setExpanded] = useState(false);

  if (!reasoning.trim()) {
    return null;
  }

  return (
    <div className="mb-3">
      <button
        type="button"
        onClick={() => setExpanded((prev) => !prev)}
        className="inline-flex items-center gap-1.5 rounded-lg px-2 py-1 text-xs font-medium text-zinc-500 transition-colors hover:bg-zinc-100 hover:text-zinc-800 cursor-pointer"
      >
        <Sparkles className="h-3 w-3 text-zinc-400" />
        <span>思考过程</span>
        {expanded ? (
          <ChevronDown className="h-3.5 w-3.5 text-zinc-400" />
        ) : (
          <ChevronRight className="h-3.5 w-3.5 text-zinc-400" />
        )}
      </button>

      {expanded && (
        <div className="mt-1.5 ml-2 border-l-2 border-zinc-200 pl-3.5 text-xs leading-relaxed whitespace-pre-wrap text-zinc-500">
          {reasoning}
        </div>
      )}
    </div>
  );
}
