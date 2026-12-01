// 展示文件、索引状态、PDF 进度与对应操作，文档身份使用后端 UUID。

import { useState } from 'react';  // 使用 React 的状态和生命周期能力。
import { FileText, Search, Trash2 } from 'lucide-react';  // 使用轻量图标表达操作。
import { toast } from 'sonner';  // 向用户显示异步操作反馈。
import type { KnowledgeDocumentItem } from '@/protocol/api';  // 复用前后端互通的数据契约。
import { ApiError } from '@/shared/api/http';  // 引入 @/shared/api/http 提供的能力。
import { Badge } from '@/shared/components/ui/Badge';  // 引入 @/shared/components/ui/Badge 提供的能力。
import { Button } from '@/shared/components/ui/Button';  // 引入 @/shared/components/ui/Button 提供的能力。
import { Switch } from '@/shared/components/ui/Switch';  // 引入 @/shared/components/ui/Switch 提供的能力。
import { useRetryKnowledgeDocument, useToggleKnowledgeDocument } from '../api';  // 引入 ../api 提供的能力。

function formatBytes(bytes: number): string {  // 声明 formatBytes 的调用入口及其输入约定。
  if (bytes < 1024) return `${bytes} B`;  // 仅在当前条件满足时执行后续逻辑。
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;  // 仅在当前条件满足时执行后续逻辑。
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;  // 以当前分支的结果结束本步骤。
}  // 结束或衔接当前声明、表达式或组件参数。

function formatDateTime(iso: string): string {  // 声明 formatDateTime 的调用入口及其输入约定。
  const date = new Date(iso);  // 计算或保存 date。
  if (Number.isNaN(date.getTime())) return iso;  // 仅在当前条件满足时执行后续逻辑。
  return date.toLocaleString('zh-CN', { hour12: false });  // 以当前分支的结果结束本步骤。
}  // 结束或衔接当前声明、表达式或组件参数。

// 主状态负责区分待入库、失败和就绪；处理中的细分阶段由 ingest_stage 提供。
function statusBadge({ status, enabled, ingest_stage }: KnowledgeDocumentItem) {  // 声明 statusBadge 的调用入口及其输入约定。
  if (status === 'uploaded') {  // 仅在当前条件满足时执行后续逻辑。
    return { tone: 'neutral' as const, label: '待入库' };  // 返回这一分支计算出的对象。
  }  // 结束或衔接当前声明、表达式或组件参数。
  if (status === 'failed') {  // 仅在当前条件满足时执行后续逻辑。
    return { tone: 'red' as const, label: '入库失败' };  // 返回这一分支计算出的对象。
  }  // 结束或衔接当前声明、表达式或组件参数。
  if (status === 'processing') {  // 仅在当前条件满足时执行后续逻辑。
    const label = ingest_stage === 'queued' ? '排队中' : ingest_stage === 'parsing' ? '解析中' : '索引中';  // 计算或保存 label。
    return { tone: 'blue' as const, label };  // 返回这一分支计算出的对象。
  }  // 结束或衔接当前声明、表达式或组件参数。
  return enabled  // 以当前分支的结果结束本步骤。
    ? { tone: 'green' as const, label: '已就绪' }  // 补全当前数据结构或表达式的这一项。
    : { tone: 'neutral' as const, label: '已停用' };  // 补全当前数据结构或表达式的这一项。
}  // 结束或衔接当前声明、表达式或组件参数。

interface KnowledgeDocumentListProps {  // 定义 KnowledgeDocumentListProps 所使用的字段或可选类型。
  documents: KnowledgeDocumentItem[];  // 提供 documents 的值或类型约束。
  updatedAt: string;  // 提供 updatedAt 的值或类型约束。
  ingestDisabled: boolean;  // 提供 ingestDisabled 的值或类型约束。
  deleting: boolean;  // 提供 deleting 的值或类型约束。
  onIngest: (docId: string) => void;  // 将 onIngest 交给此控件处理交互。
  onDelete: (document: KnowledgeDocumentItem) => void;  // 将 onDelete 交给此控件处理交互。
}  // 结束或衔接当前声明、表达式或组件参数。

export function KnowledgeDocumentList({  // 声明 KnowledgeDocumentList 的调用入口及其输入约定。
  documents, updatedAt, ingestDisabled, deleting, onIngest, onDelete,  // 补全当前数据结构或表达式的这一项。
}: KnowledgeDocumentListProps) {  // 补全当前数据结构或表达式的这一项。
  const [searchQuery, setSearchQuery] = useState('');  // 从 Hook 取得并跟踪 searchQuery。
  const retryDocMutation = useRetryKnowledgeDocument();  // 从 Hook 取得并跟踪 retryDocMutation。
  const toggleDocMutation = useToggleKnowledgeDocument();  // 从 Hook 取得并跟踪 toggleDocMutation。
  const query = searchQuery.trim().toLowerCase();  // 计算或保存 query。
  const filteredDocuments = documents.filter((doc) => doc.name.toLowerCase().includes(query));  // 计算或保存 filteredDocuments。

  return (  // 返回当前状态下的组件内容。
    <div className="overflow-hidden rounded-2xl border border-zinc-200/80 bg-white shadow-2xs">{/* 用容器组织本组内容和布局。 */}
      <div className="flex items-center justify-between border-b border-zinc-100 px-4 py-2.5">{/* 用容器组织本组内容和布局。 */}
        <div className="relative w-64">{/* 用容器组织本组内容和布局。 */}
          <Search className="pointer-events-none absolute top-1/2 left-2.5 h-3.5 w-3.5 -translate-y-1/2 text-zinc-400" />{/* 渲染 Search 组件或元素。 */}
          <input /* 渲染 input 组件或元素。 */
            value={searchQuery} /* 设置控件的当前值。 */
            onChange={(e) => setSearchQuery(e.target.value)} /* 设置输入值变化时更新上层状态。 */
            placeholder="筛选文档名称..." /* 提供 placeholder 的值或类型约束。 */
            className="h-7 w-full rounded-lg bg-zinc-50 pr-2.5 pl-8 text-xs text-zinc-800 placeholder:text-zinc-400 focus:bg-zinc-100/80 focus:outline-none" /* 记录保持组件基础样式并合并局部样式。 */
          />{/* 结束或衔接当前声明、表达式或组件参数。 */}
        </div>{/* 结束 div 对应的界面区域。 */}
        <span className="text-[11px] text-zinc-400">{/* 渲染行内文字或图标。 */}
          最近更新：{formatDateTime(updatedAt)}{/* 呈现当前控件的可见文本或子项。 */}
        </span>{/* 结束 span 对应的界面区域。 */}
      </div>{/* 结束 div 对应的界面区域。 */}

      {filteredDocuments.length === 0 ? (  // 补全当前数据结构或表达式的这一项。
        <div className="py-10 text-center text-xs text-zinc-400">暂无匹配文档</div>  // 用容器组织本组内容和布局。
      ) : (  // 补全当前数据结构或表达式的这一项。
        <div className="divide-y divide-zinc-100">{/* 用容器组织本组内容和布局。 */}
          {filteredDocuments.map((doc) => {  // 补全当前数据结构或表达式的这一项。
            const badge = statusBadge(doc);  // 计算或保存 badge。
            return (  // 返回当前状态下的组件内容。
              <div /* 用容器组织本组内容和布局。 */
                key={doc.doc_id} /* 设置保持列表项在刷新和排序后的身份。 */
                className="flex items-center justify-between gap-4 px-4 py-3 text-xs transition-colors hover:bg-zinc-50/60" /* 记录保持组件基础样式并合并局部样式。 */
              >{/* 结束或衔接当前声明、表达式或组件参数。 */}
                <div className="flex min-w-0 items-center gap-3">{/* 用容器组织本组内容和布局。 */}
                  <div className="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg border border-zinc-200/80 bg-zinc-50 text-zinc-600">{/* 用容器组织本组内容和布局。 */}
                    <FileText className="h-4 w-4" />{/* 渲染 FileText 组件或元素。 */}
                  </div>{/* 结束 div 对应的界面区域。 */}
                  <div className="min-w-0">{/* 用容器组织本组内容和布局。 */}
                    <div className="truncate font-medium text-zinc-900">{doc.name}</div>{/* 用容器组织本组内容和布局。 */}
                    <div className="mt-0.5 flex flex-wrap items-center gap-2 text-[11px] text-zinc-400">{/* 用容器组织本组内容和布局。 */}
                      <span>{doc.file_type}</span>{/* 渲染行内文字或图标。 */}
                      <span>·</span>{/* 渲染行内文字或图标。 */}
                      <span>{formatBytes(doc.size_bytes)}</span>{/* 渲染行内文字或图标。 */}
                      {doc.status !== 'uploaded' && (  // 补全当前数据结构或表达式的这一项。
                        <>{/* 将一组 JSX 子项合并，避免额外的 DOM 容器。 */}
                          <span>·</span>{/* 渲染行内文字或图标。 */}
                          <span>{doc.parent_chunks} 父块 / {doc.child_chunks} 子块</span>{/* 渲染行内文字或图标。 */}
                        </>  // 结束当前 JSX 片段。
                      )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
                      <span>·</span>{/* 渲染行内文字或图标。 */}
                      <span>{formatDateTime(doc.uploaded_at)}</span>{/* 渲染行内文字或图标。 */}
                    </div>{/* 结束 div 对应的界面区域。 */}
                    {doc.pages_done != null && doc.pages_total != null && (  // 补全当前数据结构或表达式的这一项。
                      <div className="mt-1 text-[11px] text-zinc-500">{/* 用容器组织本组内容和布局。 */}
                        已解析 {doc.pages_done} / {doc.pages_total} 页{/* 呈现当前控件的可见文本或子项。 */}
                      </div>  // 结束 div 对应的界面区域。
                    )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
                    {doc.error_message && (  // 补全当前数据结构或表达式的这一项。
                      <div className="mt-1 text-[11px] text-red-600">{/* 用容器组织本组内容和布局。 */}
                        {doc.error_message}{/* 将表达式计算的值放入当前界面区域。 */}
                      </div>  // 结束 div 对应的界面区域。
                    )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
                  </div>{/* 结束 div 对应的界面区域。 */}
                </div>{/* 结束 div 对应的界面区域。 */}

                <div className="flex shrink-0 items-center gap-3">{/* 用容器组织本组内容和布局。 */}
                  <Badge tone={badge.tone}>{badge.label}</Badge>{/* 渲染 Badge 组件或元素。 */}
                  {doc.status === 'uploaded' && (  // 补全当前数据结构或表达式的这一项。
                    <Button /* 渲染 Button 组件或元素。 */
                      type="button" /* 设置声明控件语义或载荷类型。 */
                      size="sm" /* 提供 size 的值或类型约束。 */
                      variant="outline" /* 提供 variant 的值或类型约束。 */
                      disabled={ingestDisabled} /* 设置当前是否禁止交互。 */
                      onClick={() => onIngest(doc.doc_id)} /* 设置在用户点击时触发动作。 */
                    >{/* 结束或衔接当前声明、表达式或组件参数。 */}
                      配置并入库{/* 呈现当前控件的可见文本或子项。 */}
                    </Button>  // 结束 Button 对应的界面区域。
                  )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
                  {doc.status === 'failed' && (  // 补全当前数据结构或表达式的这一项。
                    <Button /* 渲染 Button 组件或元素。 */
                      size="sm" /* 提供 size 的值或类型约束。 */
                      variant="outline" /* 提供 variant 的值或类型约束。 */
                      disabled={retryDocMutation.isPending} /* 设置当前是否禁止交互。 */
                      onClick={() => retryDocMutation.mutate(  // 设置在用户点击时触发动作。
                        { doc_id: doc.doc_id },  // 补全当前数据结构或表达式的这一项。
                        {  // 结束或衔接当前声明、表达式或组件参数。
                          onError: (err) => toast.error(err instanceof ApiError ? err.message : '重新入队失败'),  // 记录在失败时输出可恢复的提示。
                        },  // 结束或衔接当前声明、表达式或组件参数。
                      )} /* 结束或衔接当前声明、表达式或组件参数。 */
                    >{/* 结束或衔接当前声明、表达式或组件参数。 */}
                      重试入库{/* 呈现当前控件的可见文本或子项。 */}
                    </Button>  // 结束 Button 对应的界面区域。
                  )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
                  {doc.status === 'ready' && (  // 补全当前数据结构或表达式的这一项。
                    <Switch /* 渲染 Switch 组件或元素。 */
                      checked={doc.enabled} /* 提供 checked 的值或类型约束。 */
                      disabled={toggleDocMutation.isPending} /* 设置当前是否禁止交互。 */
                      onCheckedChange={(checked) =>  // 将 onCheckedChange 交给此控件处理交互。
                        toggleDocMutation.mutate(  // 执行 toggleDocMutation.mutate，更新或消费当前数据。
                          { doc_id: doc.doc_id, enabled: checked },  // 补全当前数据结构或表达式的这一项。
                          {  // 结束或衔接当前声明、表达式或组件参数。
                            onError: (err) => toast.error(  // 记录在失败时输出可恢复的提示。
                              err instanceof ApiError ? err.message : '切换文档状态失败',  // 补全当前数据结构或表达式的这一项。
                            ),  // 结束或衔接当前声明、表达式或组件参数。
                          },  // 结束或衔接当前声明、表达式或组件参数。
                        )  // 结束或衔接当前声明、表达式或组件参数。
                      } /* 结束或衔接当前声明、表达式或组件参数。 */
                    />  // 结束或衔接当前声明、表达式或组件参数。
                  )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
                  <button /* 显示可操作按钮。 */
                    type="button" /* 设置声明控件语义或载荷类型。 */
                    title="移除文档" /* 设置用于标题或弹窗的简短名称。 */
                    disabled={doc.status === 'processing' || deleting} /* 设置当前是否禁止交互。 */
                    onClick={() => onDelete(doc)} /* 设置在用户点击时触发动作。 */
                    className="rounded-lg p-1.5 text-zinc-400 transition-colors hover:bg-red-50 hover:text-red-600 cursor-pointer" /* 记录保持组件基础样式并合并局部样式。 */
                  >{/* 结束或衔接当前声明、表达式或组件参数。 */}
                    <Trash2 className="h-3.5 w-3.5" />{/* 渲染 Trash2 组件或元素。 */}
                  </button>{/* 结束 button 对应的界面区域。 */}
                </div>{/* 结束 div 对应的界面区域。 */}
              </div>  // 结束 div 对应的界面区域。
            );  // 结束或衔接当前声明、表达式或组件参数。
          })}{/* 结束或衔接当前声明、表达式或组件参数。 */}
        </div>  // 结束 div 对应的界面区域。
      )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
    </div>  // 结束 div 对应的界面区域。
  );  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。
