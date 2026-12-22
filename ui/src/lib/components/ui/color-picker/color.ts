/** Hue 0-360, saturation and value 0-100. */
export interface Hsv {
  h: number;
  s: number;
  v: number;
}

/** Accepts `#RRGGBB` or `#RGB`, with or without `#`; returns lowercase `#rrggbb`. */
export function normalizeHex(raw: string): string | null {
  const hex = raw.trim().replace(/^#/, "").toLowerCase();
  if (/^[0-9a-f]{6}$/.test(hex)) return `#${hex}`;
  return /^[0-9a-f]{3}$/.test(hex) ? `#${[...hex].map((c) => c + c).join("")}` : null;
}

/** Greys have no hue and black has no saturation, so keep the previous ones to stop the thumbs jumping. */
export function hexToHsv(hex: string, previous: Hsv = { h: 0, s: 0, v: 0 }): Hsv {
  const [r, g, b] = [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255);
  const max = Math.max(r, g, b);
  const delta = max - Math.min(r, g, b);
  if (max === 0) return { ...previous, v: 0 };
  if (delta === 0) return { h: previous.h, s: 0, v: max * 100 };
  const sextant =
    max === r ? ((g - b) / delta + 6) % 6 : max === g ? (b - r) / delta + 2 : (r - g) / delta + 4;
  return { h: sextant * 60, s: (delta / max) * 100, v: max * 100 };
}

export function hsvToHex({ h, s, v }: Hsv): string {
  const channel = (n: number) => {
    const k = (n + h / 60) % 6;
    const value = (v / 100) * (1 - (s / 100) * Math.max(0, Math.min(k, 4 - k, 1)));
    return Math.round(value * 255)
      .toString(16)
      .padStart(2, "0");
  };
  return `#${channel(5)}${channel(3)}${channel(1)}`;
}
