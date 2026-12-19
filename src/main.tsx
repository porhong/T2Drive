import './theme';
import { CSPProvider } from '@base-ui/react/csp-provider';
import { isTauri } from '@tauri-apps/api/core';
import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { App } from './App';
import './app.css';

// Lets the interface be worked on in a normal browser: npm run dev, then http://localhost:5173.
if (import.meta.env.DEV && !isTauri()) {
  const { installMock } = await import('./dev-mock');
  installMock();
}

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <CSPProvider disableStyleElements>
      <App />
    </CSPProvider>
  </StrictMode>,
);
