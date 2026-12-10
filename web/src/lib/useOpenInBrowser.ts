import { useMutation } from '@tanstack/react-query';
import { useNavigate } from 'react-router';
import { api } from '../api/client';

/** Opens an address in a new tab of Questr's browser, then shows that tab on the Browser page. */
export function useOpenInBrowser() {
  const navigate = useNavigate();
  return useMutation({
    mutationFn: (url: string) => api.openTab(url),
    onSuccess: ({ targetId }) => navigate(`/browser?tab=${encodeURIComponent(targetId)}`),
  });
}
