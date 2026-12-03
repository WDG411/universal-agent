import { create } from 'zustand';
import { persist } from 'zustand/middleware';
import type { ModelRole, ModelRoleOptions, ModelSelections } from '@/protocol/api';

interface ModelPreferences {
  byAccount: Partial<Record<number, ModelSelections>>;
  select: (accountId: number, role: ModelRole, model?: string) => void;
}

export const useModelPreferences = create<ModelPreferences>()(
  persist(
    (set) => ({
      byAccount: {},
      select: (accountId, role, model) => set((state) => {
        const selections = { ...state.byAccount[accountId] };
        if (model) selections[role] = model;
        else delete selections[role];
        return { byAccount: { ...state.byAccount, [accountId]: selections } };
      }),
    }),
    {
      name: 'learn-agent-chat-model-preferences',
      partialize: ({ byAccount }) => ({ byAccount }),
    },
  ),
);

export function resolveModelSelections(
  selections: ModelSelections,
  options: readonly ModelRoleOptions[],
): ModelSelections {
  const resolved: ModelSelections = {};
  for (const { role, models } of options) {
    const selected = selections[role];
    if (selected && models.includes(selected)) resolved[role] = selected;
  }
  return resolved;
}
