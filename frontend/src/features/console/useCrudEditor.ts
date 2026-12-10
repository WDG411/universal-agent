// 控制台 CRUD 弹窗状态机与统一 ApiError Toast 反馈 Facade Hook：
// 收口 create / edit / delete 弹窗态、表单草稿重置以及 TanStack Mutation 的统一成功/错误提示。

import { useCallback, useEffect, useRef, useState } from 'react';
import { toast } from 'sonner';
import { ApiError } from '@/shared/api/http';

export type CrudEditorState<TItem> =
  | { kind: 'create' }
  | { kind: 'edit'; item: TItem }
  | { kind: 'delete'; item: TItem };

export interface UseCrudEditorOptions<TItem, TForm> {
  emptyForm: () => TForm;
  toForm: (item: TItem) => TForm;
}

export function formatApiError(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

export interface MutationToastOptions<TData> {
  successMessage?: string | ((data: TData) => string);
  errorFallback: string;
  onSuccess?: (data: TData) => void;
  onError?: (err: unknown) => void;
}

export function useActionToast() {
  const notifySuccess = useCallback((message: string) => {
    toast.success(message);
  }, []);

  const notifyError = useCallback((err: unknown, fallback: string) => {
    toast.error(formatApiError(err, fallback));
  }, []);

  const mutationCallbacks = useCallback(
    <TData,>(options: MutationToastOptions<TData>) => ({
      onSuccess: (data: TData) => {
        options.onSuccess?.(data);
        if (options.successMessage) {
          const msg =
            typeof options.successMessage === 'function'
              ? options.successMessage(data)
              : options.successMessage;
          if (msg) toast.success(msg);
        }
      },
      onError: (err: unknown) => {
        options.onError?.(err);
        toast.error(formatApiError(err, options.errorFallback));
      },
    }),
    [],
  );

  return {
    notifySuccess,
    notifyError,
    mutationCallbacks,
  };
}

export function useCrudEditor<TItem, TForm>({
  emptyForm,
  toForm,
}: UseCrudEditorOptions<TItem, TForm>) {
  const [editor, setEditor] = useState<CrudEditorState<TItem> | null>(null);
  const [form, setForm] = useState<TForm>(() => emptyForm());

  const emptyFormRef = useRef(emptyForm);
  const toFormRef = useRef(toForm);
  useEffect(() => {
    emptyFormRef.current = emptyForm;
    toFormRef.current = toForm;
  }, [emptyForm, toForm]);

  const openCreate = useCallback(() => {
    setForm(emptyFormRef.current());
    setEditor({ kind: 'create' });
  }, []);

  const openEdit = useCallback((item: TItem) => {
    setForm(toFormRef.current(item));
    setEditor({ kind: 'edit', item });
  }, []);

  const openDelete = useCallback((item: TItem) => {
    setEditor({ kind: 'delete', item });
  }, []);

  const close = useCallback(() => {
    setEditor(null);
  }, []);

  const setField = useCallback(<K extends keyof TForm>(key: K, value: TForm[K]) => {
    setForm((prev) => ({ ...prev, [key]: value }));
  }, []);

  const patchForm = useCallback((patch: Partial<TForm>) => {
    setForm((prev) => ({ ...prev, ...patch }));
  }, []);

  return {
    editor,
    form,
    setForm,
    setField,
    patchForm,
    openCreate,
    openEdit,
    openDelete,
    close,
  };
}
