import { Link } from 'react-router-dom';
import { ArrowLeft } from 'lucide-react';
import { ModelCatalogPanel } from '@/features/console/ModelCatalogPanel';

export function ModelConfigWorkspace() {
  return (
    <div className="min-h-screen bg-slate-50">
      <header className="border-b border-slate-200 bg-white px-6 py-3.5">
        <div className="mx-auto flex max-w-5xl items-center gap-3">
          <Link
            to="/"
            className="inline-flex items-center gap-1 rounded-lg border border-slate-200 px-2.5 py-1.5 text-xs font-medium text-slate-700 hover:bg-slate-50"
          >
            <ArrowLeft className="h-3.5 w-3.5" />
            返回对话
          </Link>
          <h1 className="text-base font-semibold text-slate-900">模型与 API 配置</h1>
        </div>
      </header>

      <main className="mx-auto max-w-5xl px-6 py-6">
        <ModelCatalogPanel />
      </main>
    </div>
  );
}

export default ModelConfigWorkspace;
