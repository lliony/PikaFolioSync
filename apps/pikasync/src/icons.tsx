const paths = {
  phone: 'M7 2h10a2 2 0 0 1 2 2v16a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2ZM10 18h4',
  computer: 'M4 4h16a1 1 0 0 1 1 1v11H3V5a1 1 0 0 1 1-1ZM1 20h22',
  refresh: 'M21 4v6h-6M3 20v-6h6m12-4a9 9 0 0 0-16-4m-2 8a9 9 0 0 0 16 4',
  copy: 'M9 8h10a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H9a2 2 0 0 1-2-2V10a2 2 0 0 1 2-2Zm7-4a2 2 0 0 0-2-2H5a2 2 0 0 0-2 2v11',
  folder: 'M3 19V5a1 1 0 0 1 1-1h5l2 3h9a1 1 0 0 1 1 1v2H6L3 19h16l3-9',
  check: 'm4 12 5 5L20 6',
  file: 'M5 2h9l5 5v15H5V2Zm9 0v6h5M9 13h6m-6 4h4',
  close: 'm6 6 12 12M6 18 18 6',
  lock: 'M5 10h14v11H5Zm3 0V7a4 4 0 0 1 8 0v3m-4 5v2',
  upload: 'M12 16V3m-5 5 5-5 5 5M3 15v5h18v-5',
  send: 'M21 3 3 10l8 3 3 8 7-18Zm0 0L11 13',
  history: 'M3 4v6h6m-6 0a9 9 0 1 1 2 8m7-11v5l3 2',
  wifi: 'M2 8a16 16 0 0 1 20 0M5 12a11 11 0 0 1 14 0m-11 4a6 6 0 0 1 8 0m-4 4h.01',
  share: 'M4 7h16l-5-5m5 5-5 5m5 5H4l5-5m-5 5 5 5',
  qr: 'M3 3h7v7H3Zm11 0h7v7h-7ZM3 14h7v7H3Zm11 0v3h3v4m4-7v3m0 4h.01M14 21h.01',
  download: 'M12 3v12m-5-5 5 5 5-5M4 17v2a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-2',
  info: 'M12 16v-4m0-4h.01M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18Z',
};

export function Icon({ name, size = 16 }: { name: keyof typeof paths; size?: number }) {
  return <svg aria-hidden="true" width={size} height={size} viewBox="0 0 24 24"
    fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round">
    <path d={paths[name]} />
  </svg>;
}
