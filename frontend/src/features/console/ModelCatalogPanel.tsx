import { useState, type FormEvent } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { AlertTriangle, Cpu, KeyRound, Layers, PlugZap, Plus, Trash2 } from 'lucide-react';
import { toast } from 'sonner';
import { PillBadge } from '@/shared/components/PillBadge';
import {
  createUserModel,
  createUserPlatform,
  deleteUserModel,
  deleteUserPlatform,
  fetchUserModelCatalog,
  setUserRoleBinding,
  testModelConnection,
  updateUserModel,
  updateUserPlatform,
} from './consoleApi';

type SubTab = 'platforms' | 'models' | 'roles';

interface EditingPlatformOrigin {
  provider: string;
  base_url: string;
}

export function ModelCatalogPanel() {
  const queryClient = useQueryClient();
  const [subTab, setSubTab] = useState<SubTab>('platforms');

  // Platform form
  const [platProvider, setPlatProvider] = useState('deepseek');
  const [platName, setPlatName] = useState('');
  const [platBaseUrl, setPlatBaseUrl] = useState('https://api.deepseek.com/v1');
  const [platApiKey, setPlatApiKey] = useState('');
  const [editingPlatformId, setEditingPlatformId] = useState<string | null>(null);
  const [editingOrigin, setEditingOrigin] = useState<EditingPlatformOrigin | null>(null);
  const [testingPlatformId, setTestingPlatformId] = useState<string | null>(null);

  // Model form
  const [modelPlatformId, setModelPlatformId] = useState('');
  const [modelUpstream, setModelUpstream] = useState('');
  const [modelDisplayName, setModelDisplayName] = useState('');
  const [modelKind, setModelKind] = useState('chat');

  const { data: catalog, isLoading } = useQuery({
    queryKey: ['user-model-catalog'],
    queryFn: fetchUserModelCatalog,
  });

  const platforms = catalog?.platforms ?? [];
  const models = catalog?.models ?? [];
  const providers = catalog?.providers ?? [];
  const roles = catalog?.roles ?? [];

  const isEndpointChanged = Boolean(
    editingPlatformId &&
      editingOrigin &&
      (platProvider !== editingOrigin.provider ||
        platBaseUrl.trim() !== editingOrigin.base_url.trim()),
  );

  function invalidateAllModelQueries() {
    void queryClient.invalidateQueries({ queryKey: ['user-model-catalog'] });
    void queryClient.invalidateQueries({ queryKey: ['chat-models'] });
    void queryClient.invalidateQueries({ queryKey: ['admin-models'] });
  }

  function resetPlatformForm() {
    setEditingPlatformId(null);
    setEditingOrigin(null);
    setPlatName('');
    setPlatApiKey('');
  }

  const savePlatformMutation = useMutation({
    mutationFn: async () => {
      if (editingPlatformId) {
        return updateUserPlatform({
          id: editingPlatformId,
          name: platName.trim() || undefined,
          provider: platProvider,
          base_url: platBaseUrl.trim() || undefined,
          api_key: platApiKey.trim() || undefined,
        });
      }
      return createUserPlatform({
        name: platName.trim(),
        provider: platProvider,
        base_url: platBaseUrl.trim() || undefined,
        api_key: platApiKey.trim() || undefined,
      });
    },
    onSuccess: () => {
      toast.success(editingPlatformId ? '平台配置已更新' : '平台已添加（API Key 已加密存储）');
      resetPlatformForm();
      invalidateAllModelQueries();
    },
    onError: (err) => {
      toast.error(err instanceof Error ? err.message : '保存平台失败');
    },
  });

  const testConnectionMutation = useMutation({
    mutationFn: async (platformId: string) => {
      setTestingPlatformId(platformId);
      return testModelConnection({ platform_id: platformId });
    },
    onSuccess: (res) => {
      const latencyText =
        typeof res.latency_ms === 'number' ? `（延迟 ${res.latency_ms} ms）` : '';
      if (res.ok) {
        toast.success(`${res.message || '连接正常'}${latencyText}`);
      } else {
        toast.error(`${res.message || '连接失败'}${latencyText}`);
      }
    },
    onError: (err) => {
      toast.error(err instanceof Error ? err.message : '测试连接失败');
    },
    onSettled: () => {
      setTestingPlatformId(null);
    },
  });

  const deletePlatformMutation = useMutation({
    mutationFn: (id: string) => deleteUserPlatform(id),
    onSuccess: () => {
      toast.success('平台已删除');
      invalidateAllModelQueries();
    },
    onError: (err) => {
      toast.error(err instanceof Error ? err.message : '删除平台失败');
    },
  });

  const createModelMutation = useMutation({
    mutationFn: () =>
      createUserModel({
        display_name: modelDisplayName.trim() || modelUpstream.trim(),
        upstream_name: modelUpstream.trim(),
        platform_id: modelPlatformId || platforms[0]?.id || '',
        kind: modelKind,
        enabled: true,
      }),
    onSuccess: () => {
      toast.success('模型已添加');
      setModelUpstream('');
      setModelDisplayName('');
      invalidateAllModelQueries();
    },
    onError: (err) => {
      toast.error(err instanceof Error ? err.message : '添加模型失败');
    },
  });

  const toggleModelMutation = useMutation({
    mutationFn: ({ id, enabled }: { id: string; enabled: boolean }) =>
      updateUserModel({ id, enabled }),
    onSuccess: () => {
      invalidateAllModelQueries();
    },
    onError: (err) => {
      toast.error(err instanceof Error ? err.message : '更新模型状态失败');
    },
  });

  const deleteModelMutation = useMutation({
    mutationFn: (id: string) => deleteUserModel(id),
    onSuccess: () => {
      toast.success('模型已删除');
      invalidateAllModelQueries();
    },
    onError: (err) => {
      toast.error(err instanceof Error ? err.message : '删除模型失败');
    },
  });

  const setRoleMutation = useMutation({
    mutationFn: ({ role, model_id }: { role: string; model_id: string }) =>
      setUserRoleBinding({ role, model_id }),
    onSuccess: () => {
      toast.success('职责默认模型已更新');
      invalidateAllModelQueries();
    },
    onError: (err) => {
      toast.error(err instanceof Error ? err.message : '更新职责默认模型失败');
    },
  });

  function handleProviderChange(nextProvider: string) {
    setPlatProvider(nextProvider);
    const spec = providers.find((p) => p.name === nextProvider);
    if (spec && !editingPlatformId) {
      setPlatBaseUrl(spec.default_base_url);
    }
  }

  function handlePlatformSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!platName.trim()) {
      toast.error('请填写平台名称');
      return;
    }
    if (isEndpointChanged && !platApiKey.trim() && platProvider !== 'ollama') {
      toast.error('修改平台类型或 Base URL 后，请重新确认并填写 API Key');
      return;
    }
    savePlatformMutation.mutate();
  }

  function handleModelSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const targetPlatformId = modelPlatformId || platforms[0]?.id || '';
    if (!targetPlatformId) {
      toast.error('请先在「模型平台」中添加你的平台与 API Key');
      return;
    }
    if (!modelUpstream.trim()) {
      toast.error('请填写上游模型 ID（如 deepseek-chat / qwen-plus / gpt-4o）');
      return;
    }
    createModelMutation.mutate();
  }

  return (
    <div className="space-y-5">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h2 className="text-sm font-semibold text-slate-900">个人模型平台与 API Key 配置</h2>
          <p className="mt-0.5 text-xs text-slate-500">
            所有模型均由你自己配置，API Key 在服务端使用 SEC-01 加密保存，不提供任何内置假模型。
          </p>
        </div>

        <div className="flex items-center gap-1 rounded-lg bg-slate-100 p-1">
          <button
            type="button"
            onClick={() => setSubTab('platforms')}
            className={`inline-flex items-center gap-1.5 rounded-md px-3 py-1.5 text-xs font-medium ${
              subTab === 'platforms'
                ? 'bg-white text-slate-900 shadow-xs'
                : 'text-slate-600 hover:text-slate-900'
            }`}
          >
            <KeyRound className="h-3.5 w-3.5" />
            模型平台 ({platforms.length})
          </button>
          <button
            type="button"
            onClick={() => setSubTab('models')}
            className={`inline-flex items-center gap-1.5 rounded-md px-3 py-1.5 text-xs font-medium ${
              subTab === 'models'
                ? 'bg-white text-slate-900 shadow-xs'
                : 'text-slate-600 hover:text-slate-900'
            }`}
          >
            <Cpu className="h-3.5 w-3.5" />
            模型列表 ({models.length})
          </button>
          <button
            type="button"
            onClick={() => setSubTab('roles')}
            className={`inline-flex items-center gap-1.5 rounded-md px-3 py-1.5 text-xs font-medium ${
              subTab === 'roles'
                ? 'bg-white text-slate-900 shadow-xs'
                : 'text-slate-600 hover:text-slate-900'
            }`}
          >
            <Layers className="h-3.5 w-3.5" />
            职责默认
          </button>
        </div>
      </div>

      {isLoading ? (
        <div className="rounded-xl border border-slate-200 bg-white p-8 text-center text-xs text-slate-400">
          正在加载模型配置...
        </div>
      ) : null}

      {!isLoading && subTab === 'platforms' ? (
        <div className="space-y-4">
          <form
            onSubmit={handlePlatformSubmit}
            className="rounded-xl border border-slate-200 bg-white p-4"
          >
            <div className="mb-3 flex items-center justify-between">
              <span className="text-sm font-semibold text-slate-900">
                {editingPlatformId ? '编辑模型平台' : '添加模型平台'}
              </span>
              {editingPlatformId ? (
                <button
                  type="button"
                  onClick={resetPlatformForm}
                  className="text-xs text-slate-500 hover:text-slate-800"
                >
                  取消编辑
                </button>
              ) : null}
            </div>

            <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-4">
              <select
                value={platProvider}
                onChange={(e) => handleProviderChange(e.target.value)}
                className="rounded-lg border border-slate-200 bg-white px-3 py-2 text-sm text-slate-800 focus:border-slate-500 focus:outline-none"
              >
                {(providers.length > 0
                  ? providers
                  : [
                      { name: 'deepseek', label: 'DeepSeek' },
                      { name: 'dashscope', label: '阿里百炼 (DashScope)' },
                      { name: 'openai', label: 'OpenAI' },
                      { name: 'ollama', label: 'Ollama 本地模型' },
                      { name: 'custom', label: '自定义 OpenAI 兼容平台' },
                    ]
                ).map((p) => (
                  <option key={p.name} value={p.name}>
                    {p.label}
                  </option>
                ))}
              </select>

              <input
                type="text"
                value={platName}
                onChange={(e) => setPlatName(e.target.value)}
                placeholder="平台名称（如 我的 DeepSeek）"
                className="rounded-lg border border-slate-200 px-3 py-2 text-sm focus:border-slate-500 focus:outline-none"
              />

              <input
                type="url"
                value={platBaseUrl}
                onChange={(e) => setPlatBaseUrl(e.target.value)}
                placeholder="Base URL（如 https://api.deepseek.com/v1）"
                className="rounded-lg border border-slate-200 px-3 py-2 text-sm focus:border-slate-500 focus:outline-none"
              />

              <input
                type="password"
                value={platApiKey}
                onChange={(e) => setPlatApiKey(e.target.value)}
                placeholder={
                  isEndpointChanged
                    ? '已变更端点，请重新输入 API Key'
                    : editingPlatformId
                      ? '留空则保持原 API Key 不变'
                      : '输入你的 API Key (sk-...)'
                }
                autoComplete="off"
                className={`rounded-lg border px-3 py-2 text-sm focus:outline-none ${
                  isEndpointChanged
                    ? 'border-amber-400 bg-amber-50/40 focus:border-amber-500'
                    : 'border-slate-200 focus:border-slate-500'
                }`}
              />
            </div>

            {isEndpointChanged ? (
              <div className="mt-3 flex items-center gap-2 rounded-lg border border-amber-200 bg-amber-50 px-3 py-2 text-xs text-amber-800">
                <AlertTriangle className="h-4 w-4 shrink-0 text-amber-600" />
                <span>
                  检测到已修改平台类型或 Base URL，为防止凭据误发至新端点，请重新确认并填写该平台的 API Key。
                </span>
              </div>
            ) : null}

            <div className="mt-3 flex justify-end">
              <button
                type="submit"
                disabled={savePlatformMutation.isPending}
                className="inline-flex items-center gap-1.5 rounded-lg bg-slate-900 px-4 py-1.5 text-xs font-medium text-white hover:bg-slate-800 disabled:opacity-50"
              >
                <Plus className="h-3.5 w-3.5" />
                {savePlatformMutation.isPending
                  ? '保存中...'
                  : editingPlatformId
                    ? '更新平台'
                    : '保存平台'}
              </button>
            </div>
          </form>

          <div className="rounded-xl border border-slate-200 bg-white">
            {platforms.length === 0 ? (
              <div className="p-8 text-center text-xs text-slate-400">
                暂未配置任何模型平台。请在上方添加你自己的平台与 API Key。
              </div>
            ) : (
              <div className="divide-y divide-slate-100">
                {platforms.map((plat) => {
                  const isTesting =
                    testConnectionMutation.isPending && testingPlatformId === plat.id;
                  return (
                    <div
                      key={plat.id}
                      className="flex flex-wrap items-center justify-between gap-3 px-4 py-3"
                    >
                      <div className="min-w-0">
                        <div className="flex items-center gap-2">
                          <span className="text-sm font-medium text-slate-900">{plat.name}</span>
                          <PillBadge tone="info">{plat.provider}</PillBadge>
                          <PillBadge tone={plat.has_api_key ? 'success' : 'warning'}>
                            {plat.has_api_key ? '已配置 API Key' : '未填 API Key'}
                          </PillBadge>
                        </div>
                        <div className="mt-0.5 truncate text-xs text-slate-500">
                          {plat.base_url || '未设置 Base URL'}
                        </div>
                      </div>

                      <div className="flex items-center gap-2">
                        <button
                          type="button"
                          onClick={() => testConnectionMutation.mutate(plat.id)}
                          disabled={isTesting}
                          className="inline-flex items-center gap-1 rounded-md border border-sky-200 bg-sky-50/60 px-2.5 py-1 text-xs font-medium text-sky-700 hover:bg-sky-50 disabled:opacity-50"
                        >
                          <PlugZap className="h-3.5 w-3.5" />
                          {isTesting ? '测试中...' : '测试连接'}
                        </button>
                        <button
                          type="button"
                          onClick={() => {
                            setEditingPlatformId(plat.id);
                            setEditingOrigin({
                              provider: plat.provider,
                              base_url: plat.base_url ?? '',
                            });
                            setPlatName(plat.name);
                            setPlatProvider(plat.provider);
                            setPlatBaseUrl(plat.base_url ?? '');
                            setPlatApiKey('');
                          }}
                          className="rounded-md border border-slate-200 px-2.5 py-1 text-xs font-medium text-slate-700 hover:bg-slate-50"
                        >
                          编辑
                        </button>
                        <button
                          type="button"
                          onClick={() => deletePlatformMutation.mutate(plat.id)}
                          className="inline-flex items-center gap-1 rounded-md border border-rose-200 px-2.5 py-1 text-xs font-medium text-rose-600 hover:bg-rose-50"
                        >
                          <Trash2 className="h-3.5 w-3.5" />
                          删除
                        </button>
                      </div>
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        </div>
      ) : null}

      {!isLoading && subTab === 'models' ? (
        <div className="space-y-4">
          <form
            onSubmit={handleModelSubmit}
            className="rounded-xl border border-slate-200 bg-white p-4"
          >
            <div className="mb-3 text-sm font-semibold text-slate-900">添加模型</div>
            <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-4">
              <select
                value={modelPlatformId || platforms[0]?.id || ''}
                onChange={(e) => setModelPlatformId(e.target.value)}
                className="rounded-lg border border-slate-200 bg-white px-3 py-2 text-sm text-slate-800 focus:border-slate-500 focus:outline-none"
              >
                {platforms.length === 0 ? (
                  <option value="">请先添加模型平台</option>
                ) : (
                  platforms.map((plat) => (
                    <option key={plat.id} value={plat.id}>
                      {plat.name} ({plat.provider})
                    </option>
                  ))
                )}
              </select>

              <input
                type="text"
                value={modelUpstream}
                onChange={(e) => setModelUpstream(e.target.value)}
                placeholder="上游模型名（如 deepseek-chat）"
                className="rounded-lg border border-slate-200 px-3 py-2 text-sm focus:border-slate-500 focus:outline-none"
              />

              <input
                type="text"
                value={modelDisplayName}
                onChange={(e) => setModelDisplayName(e.target.value)}
                placeholder="显示名称（可选，默认同上游名）"
                className="rounded-lg border border-slate-200 px-3 py-2 text-sm focus:border-slate-500 focus:outline-none"
              />

              <select
                value={modelKind}
                onChange={(e) => setModelKind(e.target.value)}
                className="rounded-lg border border-slate-200 bg-white px-3 py-2 text-sm text-slate-800 focus:border-slate-500 focus:outline-none"
              >
                <option value="chat">对话 (chat)</option>
                <option value="embedding">向量 (embedding)</option>
                <option value="rerank">重排 (rerank)</option>
                <option value="vision">视觉 (vision)</option>
                <option value="asr">语音识别 (asr)</option>
                <option value="tts">语音合成 (tts)</option>
              </select>
            </div>

            <div className="mt-3 flex justify-end">
              <button
                type="submit"
                disabled={createModelMutation.isPending || platforms.length === 0}
                className="inline-flex items-center gap-1.5 rounded-lg bg-slate-900 px-4 py-1.5 text-xs font-medium text-white hover:bg-slate-800 disabled:opacity-50"
              >
                <Plus className="h-3.5 w-3.5" />
                {createModelMutation.isPending ? '添加中...' : '添加模型'}
              </button>
            </div>
          </form>

          <div className="rounded-xl border border-slate-200 bg-white">
            {models.length === 0 ? (
              <div className="p-8 text-center text-xs text-slate-400">
                暂无模型。请先添加平台，再在上方添加要使用的模型。
              </div>
            ) : (
              <div className="divide-y divide-slate-100">
                {models.map((m) => (
                  <div
                    key={m.id}
                    className="flex flex-wrap items-center justify-between gap-3 px-4 py-3"
                  >
                    <div className="min-w-0">
                      <div className="flex items-center gap-2">
                        <span className="text-sm font-medium text-slate-900">{m.display_name}</span>
                        <PillBadge>{m.kind}</PillBadge>
                        <PillBadge tone="info">{m.platform_name || m.provider}</PillBadge>
                      </div>
                      <div className="mt-0.5 text-xs text-slate-500">
                        上游模型：<code className="rounded bg-slate-100 px-1.5 py-0.5">{m.upstream_name}</code>
                      </div>
                    </div>

                    <div className="flex items-center gap-2">
                      <button
                        type="button"
                        onClick={() =>
                          toggleModelMutation.mutate({ id: m.id, enabled: !m.enabled })
                        }
                        className={`rounded-md border px-2.5 py-1 text-xs font-medium ${
                          m.enabled
                            ? 'border-emerald-200 bg-emerald-50 text-emerald-700'
                            : 'border-slate-200 text-slate-600 hover:bg-slate-50'
                        }`}
                      >
                        {m.enabled ? '已启用' : '已停用'}
                      </button>
                      <button
                        type="button"
                        onClick={() => deleteModelMutation.mutate(m.id)}
                        className="inline-flex items-center gap-1 rounded-md border border-rose-200 px-2.5 py-1 text-xs font-medium text-rose-600 hover:bg-rose-50"
                      >
                        <Trash2 className="h-3.5 w-3.5" />
                        删除
                      </button>
                    </div>
                  </div>
                ))}
              </div>
            )}
          </div>
        </div>
      ) : null}

      {!isLoading && subTab === 'roles' ? (
        <div className="rounded-xl border border-slate-200 bg-white divide-y divide-slate-100">
          {roles.length === 0 ? (
            <div className="p-8 text-center text-xs text-slate-400">
              暂无职责绑定配置。
            </div>
          ) : (
            roles.map((r) => {
              const candidates = models.filter((m) => m.kind === r.kind && m.enabled);
              return (
                <div
                  key={r.role}
                  className="flex flex-wrap items-center justify-between gap-3 px-4 py-3"
                >
                  <div>
                    <div className="flex items-center gap-2">
                      <span className="text-sm font-medium text-slate-900">{r.label}</span>
                      <PillBadge>{r.role}</PillBadge>
                      <PillBadge tone="info">{r.kind}</PillBadge>
                    </div>
                  </div>

                  <select
                    value={r.model_id}
                    onChange={(e) =>
                      setRoleMutation.mutate({ role: r.role, model_id: e.target.value })
                    }
                    className="min-w-52 rounded-lg border border-slate-200 bg-white px-3 py-1.5 text-xs text-slate-800 focus:border-slate-500 focus:outline-none"
                  >
                    <option value="">未指定</option>
                    {candidates.map((m) => (
                      <option key={m.id} value={m.id}>
                        {m.display_name} ({m.upstream_name})
                      </option>
                    ))}
                  </select>
                </div>
              );
            })
          )}
        </div>
      ) : null}
    </div>
  );
}
