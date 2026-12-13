import { createBrowserRouter, Navigate } from 'react-router-dom';
import { RequireAuth } from '@/features/auth/AuthGuard';
import { AuthPage } from '@/features/auth/AuthPage';
import { ChatWorkspace } from '@/features/chat/ChatWorkspace';
import { ConsoleRoute, KnowledgeRoute, ModelsRoute } from './RouteElements';

export const router = createBrowserRouter([
  {
    path: '/login',
    element: <AuthPage />,
  },
  {
    path: '/',
    element: (
      <RequireAuth>
        <ChatWorkspace />
      </RequireAuth>
    ),
  },
  {
    path: '/knowledge',
    element: <KnowledgeRoute />,
  },
  {
    path: '/models',
    element: <ModelsRoute />,
  },
  {
    path: '/console',
    element: <ConsoleRoute />,
  },
  {
    path: '*',
    element: <Navigate to="/" replace />,
  },
]);
