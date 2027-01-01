// Units: what the phone counts in, what photographers read, and the steps a slider stops at.

export type Pairs = Record<string, string>;
export const pairs = (line: string): Pairs =>
  Object.fromEntries(line.split(" ").filter((p) => p.includes("=")).map((p) => [p.slice(0, p.indexOf("=")), p.slice(p.indexOf("=") + 1)]));

export type Range = [number, number];
export function range(info: Pairs, key: string): Range | null {
  const [a, b] = (info[key] ?? "").split("..").map(Number);
  return Number.isFinite(a) && Number.isFinite(b) ? [a, b] : null;
}

const ISO = [50, 64, 80, 100, 125, 160, 200, 250, 320, 400, 500, 640, 800, 1000, 1250, 1600, 2000, 2500, 3200, 4000, 5000, 6400];
// 1/n seconds; 1/60 and 1/120 (or 1/50 and 1/100) avoid flicker under mains light.
const SHUTTER = [12000, 8000, 6400, 5000, 4000, 3200, 2500, 2000, 1600, 1250, 1000, 800, 640, 500, 400, 320, 250, 200, 160, 120, 100, 80, 60, 50, 40, 30];

const within = (list: number[], [a, b]: Range) => list.filter((v) => v >= a * 0.999 && v <= b * 1.001);
export const isoStops = (r: Range) => within(ISO, r);
export const shutterStops = (r: Range) => within(SHUTTER.map((n) => Math.round(1e9 / n)), r);

/** Index of the stop closest to `v` on a logarithmic scale. */
export const nearest = (stops: number[], v: number) =>
  stops.reduce((best, s, i) => (Math.abs(Math.log(s / v)) < Math.abs(Math.log(stops[best] / v)) ? i : best), 0);

export const shutterText = (ns: number) => (ns > 0 ? `1/${Math.round(1e9 / ns)}` : "–");
export function focusText(dioptres: number) {
  if (dioptres <= 0.101) return "∞";
  const cm = 100 / dioptres;
  return cm >= 100 ? `${(cm / 100).toFixed(1)} m` : `${Math.round(cm)} cm`;
}

export interface Lens { id: string; front: boolean; mm: number }
export const lenses = (list: string): Lens[] =>
  list.split(",").filter(Boolean).map((l) => {
    const [id, facing, mm] = l.split("/");
    return { id, front: facing === "front", mm: Number(mm) };
  });

// ---- where a spot in the lens's own picture is in the picture that programs see, both 0 to 1
export interface Turned { rotate: number; mirror: boolean; fill: boolean }
export type Spot = { x: number; y: number };
const inside = (s: Spot) => (s.x >= 0 && s.x <= 1 && s.y >= 0 && s.y <= 1 ? s : null);
/** `shape` is width / height of the picture. Null beside the picture. */
export function toLens({ x, y }: Spot, t: Turned, shape: number): Spot | null {
  const down = t.rotate === 180, part = 1 / shape ** 2;
  if (t.rotate % 180 === 0) return inside({ x: down !== t.mirror ? 1 - x : x, y: down ? 1 - y : y });
  const clockwise = t.rotate === 90;
  const across = t.fill ? x : (x - 0.5) / part + 0.5, along = t.fill ? (y - 0.5) * part + 0.5 : y;
  return inside({ x: clockwise ? along : 1 - along, y: clockwise !== t.mirror ? 1 - across : across });
}
/** The other way round. Null if the spot was cut off. */
export function fromLens({ x, y }: Spot, t: Turned, shape: number): Spot | null {
  if (t.rotate % 180 === 0) return toLens({ x, y }, t, shape);
  const part = 1 / shape ** 2, clockwise = t.rotate === 90;
  const along = clockwise ? x : 1 - x, across = clockwise !== t.mirror ? 1 - y : y;
  return inside({ x: t.fill ? across : (across - 0.5) * part + 0.5, y: t.fill ? (along - 0.5) / part + 0.5 : along });
}
