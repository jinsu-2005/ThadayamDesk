import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { App } from './App';
import './index.css';

const INLINE_SHIELD_FAVICON_DATA_URI =
  'data:image/svg+xml,' +
  encodeURIComponent(
    '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32">' +
      '<path d="M16 2.5L4.5 7v8.4C4.5 22.4 9.4 28.4 16 30c6.6-1.6 11.5-7.6 11.5-14.6V7L16 2.5z" fill="#15325B" stroke="#0F6B75" stroke-width="1.5"/>' +
      '<circle cx="16" cy="14" r="4" fill="none" stroke="#FFFFFF" stroke-width="1.6"/>' +
      '<circle cx="16" cy="14" r="1.4" fill="#2DD4BF"/>' +
      '</svg>',
  );

function ensureOfflineFavicon(): void {
  if (typeof document === 'undefined' || !document.head) return;
  if (document.head.querySelector('link[rel="icon"]')) return;
  const link = document.createElement('link');
  link.rel = 'icon';
  link.type = 'image/svg+xml';
  link.href = INLINE_SHIELD_FAVICON_DATA_URI;
  document.head.appendChild(link);
}

ensureOfflineFavicon();

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
