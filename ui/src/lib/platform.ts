/** True in the Linux build. Auto-Sync and the global hotkey only exist on Windows. */
export const isLinux = /\bLinux\b/.test(navigator.userAgent);
