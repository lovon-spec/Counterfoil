'use strict';
// Shared drawing kit for the Counterfoil plates: an engraved-plate frame,
// captions, paper-cut props and characters, and a small perspective camera.
// Every plate is a pure function of time, so frames can be exported one by one.

// A page may set window.PLATE = { H, FPS } before loading this file. The plates
// use the defaults; the survey film (survey/) is 960 x 540 at 30 fps.
const { W = 960, H = 600, SS = 2, FPS = 20 } = window.PLATE || {};
const cv = document.getElementById('c');
cv.width = W * SS; cv.height = H * SS;
let ctx = cv.getContext('2d');

// ------------------------------------------------------------------- math
const TAU = Math.PI * 2;
const clamp = (x, a = 0, b = 1) => Math.max(a, Math.min(b, x));
const lerp = (a, b, t) => a + (b - a) * t;
const seg = (t, a, b) => clamp((t - a) / (b - a));
const eio = (t) => (t < 0.5 ? 4 * t * t * t : 1 - Math.pow(-2 * t + 2, 3) / 2);
const eout = (t) => 1 - Math.pow(1 - t, 3);
const ein = (t) => t * t * t;
const eback = (t) => { const c1 = 1.9, c3 = c1 + 1; return t <= 0 ? 0 : 1 + c3 * Math.pow(t - 1, 3) + c1 * Math.pow(t - 1, 2); };
const hump = (t, a, b) => Math.sin(Math.PI * seg(t, a, b));
const win = (t, a, b, f = 0.25) => Math.min(seg(t, a, a + f), 1 - seg(t, b - f, b));
function rng(seed) {
  return function () {
    seed |= 0; seed = (seed + 0x6D2B79F5) | 0;
    let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}
const bitsOf = (n, seed, p = 0.5) => { const r = rng(seed); return Array.from({ length: n }, () => (r() < p ? 1 : 0)); };

// ----------------------------------------------------------------- colour
const C = {
  paper: '#F3ECDD', paper2: '#EAE0CA', card: '#FBF6EA', ink: '#1D2738',
  teal: '#2C6B66', tealDeep: '#1E4B47', vermilion: '#C24A2C', green: '#2D7A55',
  gold: '#C9963A', brass: '#B48A3C', indigo: '#3F5A88', plum: '#6E5E92', sage: '#6F9478',
  brick: '#A6533F', ochre: '#C99A3B', navy: '#26344D', slate: '#8E8A80',
  tape: '#E6D3A8', tapeEdge: '#B89F6E', hole: '#3B3326', blank: '#F6EFDD',
};
const ink = (a) => `rgba(29,39,56,${a})`;
function hex(c) { const n = parseInt(c.slice(1), 16); return [(n >> 16) & 255, (n >> 8) & 255, n & 255]; }
function css(a, alpha = 1) { if (typeof a === 'string') a = hex(a); return `rgba(${a[0] | 0},${a[1] | 0},${a[2] | 0},${alpha})`; }
function shade(c, k) { const a = typeof c === 'string' ? hex(c) : c; return k <= 1 ? a.map((v) => v * k) : a.map((v) => v + (255 - v) * (k - 1)); }
function mix(c1, c2, t) { const a = typeof c1 === 'string' ? hex(c1) : c1, b = typeof c2 === 'string' ? hex(c2) : c2; return a.map((v, i) => lerp(v, b[i], t)); }

const FONT = {
  didot: 'Didot, "Bodoni 72", "Iowan Old Style", serif',
  serif: '"Iowan Old Style", Charter, Georgia, serif',
  sans: '"Avenir Next", Avenir, "Helvetica Neue", sans-serif',
  script: '"Snell Roundhand", "Apple Chancery", cursive',
  mono: 'Menlo, Monaco, monospace',
};

// ------------------------------------------------------------------- text
function text(s, x, y, font, color = C.ink, align = 'left', base = 'middle', spacing = 0) {
  ctx.font = font; ctx.fillStyle = color; ctx.textAlign = align; ctx.textBaseline = base;
  ctx.letterSpacing = spacing + 'px'; ctx.fillText(s, x, y); ctx.letterSpacing = '0px';
}
function textW(s, font, spacing = 0) {
  ctx.font = font; ctx.letterSpacing = spacing + 'px';
  const w = ctx.measureText(s).width; ctx.letterSpacing = '0px'; return w;
}
// Mixed runs on one line: [[text, font, color], ...], aligned as a whole.
function runs(parts, x, y, align = 'left') {
  const ws = parts.map(([s, f]) => textW(s, f));
  let cx = align === 'center' ? x - ws.reduce((a, b) => a + b, 0) / 2 : align === 'right' ? x - ws.reduce((a, b) => a + b, 0) : x;
  parts.forEach(([s, f, c], i) => { text(s, cx, y, f, c || C.ink, 'left'); cx += ws[i]; });
}

// ----------------------------------------------------------------- shapes
function withAlpha(a, fn) { if (a <= 0) return; ctx.save(); ctx.globalAlpha *= a; fn(); ctx.restore(); }
function shadowOn(dx = 2, dy = 3, a = 0.2) { ctx.shadowColor = `rgba(70,50,24,${a})`; ctx.shadowOffsetX = dx * SS; ctx.shadowOffsetY = dy * SS; ctx.shadowBlur = 0; }
function shadowOff() { ctx.shadowColor = 'transparent'; ctx.shadowOffsetX = 0; ctx.shadowOffsetY = 0; }
function rr(x, y, w, h, r) { ctx.beginPath(); ctx.roundRect(x, y, w, h, r); }
function fillRR(x, y, w, h, r, fill, stroke, lw = 1) {
  rr(x, y, w, h, r);
  if (fill) { ctx.fillStyle = fill; ctx.fill(); }
  if (stroke) { ctx.strokeStyle = stroke; ctx.lineWidth = lw; ctx.stroke(); }
}
function line(x1, y1, x2, y2, color = C.ink, lw = 1, dash) {
  ctx.save(); ctx.strokeStyle = color; ctx.lineWidth = lw; ctx.lineCap = 'round';
  if (dash) ctx.setLineDash(dash);
  ctx.beginPath(); ctx.moveTo(x1, y1); ctx.lineTo(x2, y2); ctx.stroke(); ctx.restore();
}
function circle(x, y, r, fill, stroke, lw = 1) {
  ctx.beginPath(); ctx.arc(x, y, r, 0, TAU);
  if (fill) { ctx.fillStyle = fill; ctx.fill(); }
  if (stroke) { ctx.strokeStyle = stroke; ctx.lineWidth = lw; ctx.stroke(); }
}
// Curved arrow from a to b, drawn up to `progress`.
function arrow(x1, y1, x2, y2, o = {}) {
  const { color = C.ink, lw = 1.4, head = 7, bend = 0, dash, progress = 1, alpha = 1 } = o;
  if (progress <= 0 || alpha <= 0) return;
  const mx = (x1 + x2) / 2, my = (y1 + y2) / 2, dx = x2 - x1, dy = y2 - y1, L = Math.hypot(dx, dy) || 1;
  const cx = mx - (dy / L) * bend, cy = my + (dx / L) * bend;
  const q = (t) => [(1 - t) ** 2 * x1 + 2 * (1 - t) * t * cx + t * t * x2, (1 - t) ** 2 * y1 + 2 * (1 - t) * t * cy + t * t * y2];
  ctx.save(); ctx.globalAlpha *= alpha; ctx.strokeStyle = color; ctx.lineWidth = lw; ctx.lineCap = 'round';
  if (dash) ctx.setLineDash(dash);
  ctx.beginPath(); ctx.moveTo(x1, y1);
  const n = 28; for (let i = 1; i <= n; i++) { const [px, py] = q((i / n) * progress); ctx.lineTo(px, py); }
  ctx.stroke(); ctx.setLineDash([]);
  const [ex, ey] = q(progress), [px, py] = q(Math.max(0, progress - 0.04));
  const a = Math.atan2(ey - py, ex - px);
  ctx.fillStyle = color; ctx.beginPath();
  ctx.moveTo(ex, ey); ctx.lineTo(ex - head * Math.cos(a - 0.42), ey - head * Math.sin(a - 0.42));
  ctx.lineTo(ex - head * Math.cos(a + 0.42), ey - head * Math.sin(a + 0.42)); ctx.closePath(); ctx.fill();
  ctx.restore();
}
function checkMark(x, y, s, color, lw = 2.2) {
  ctx.save(); ctx.strokeStyle = color; ctx.lineWidth = lw; ctx.lineCap = 'round'; ctx.lineJoin = 'round';
  ctx.beginPath(); ctx.moveTo(x - 4.2 * s, y + 0.2 * s); ctx.lineTo(x - 1.2 * s, y + 3.2 * s); ctx.lineTo(x + 4.6 * s, y - 3.6 * s); ctx.stroke(); ctx.restore();
}
function crossMark(x, y, s, color, lw = 2.2) {
  ctx.save(); ctx.strokeStyle = color; ctx.lineWidth = lw; ctx.lineCap = 'round';
  ctx.beginPath(); ctx.moveTo(x - 4 * s, y - 4 * s); ctx.lineTo(x + 4 * s, y + 4 * s); ctx.moveTo(x + 4 * s, y - 4 * s); ctx.lineTo(x - 4 * s, y + 4 * s); ctx.stroke(); ctx.restore();
}
function badge(x, y, s, fill, kind = 'check', r = 11.5) {
  if (s <= 0) return;
  ctx.save(); ctx.translate(x, y); ctx.scale(s, s);
  circle(1, 2, r, 'rgba(60,44,22,0.2)'); circle(0, 0, r, fill);
  circle(0, 0, r - 2.5, null, 'rgba(251,246,234,0.9)', 1.2);
  if (kind === 'check') checkMark(0, 0.5, r / 11, '#FBF6EA', 2.4); else crossMark(0, 0, r / 11, '#FBF6EA', 2.4);
  ctx.restore();
}
function chip(x, y, label, value, color = C.ink, alpha = 1, align = 'left') {
  if (alpha <= 0) return;
  ctx.save(); ctx.globalAlpha *= alpha;
  const lw = textW(label, `500 12px ${FONT.sans}`), vw = textW(value, `700 12px ${FONT.sans}`);
  const w = lw + vw + 30, h = 26, x0 = align === 'left' ? x : align === 'right' ? x - w : x - w / 2;
  fillRR(x0, y - h / 2, w, h, 13, 'rgba(251,246,234,0.97)', ink(0.35));
  text(label, x0 + 12, y + 0.5, `500 12px ${FONT.sans}`, ink(0.7));
  text(value, x0 + 18 + lw, y + 0.5, `700 12px ${FONT.sans}`, color);
  ctx.restore();
}
// A label with a leader line to one or more points.
function callout(lines, x, y, targets, alpha = 1, align = 'left') {
  if (alpha <= 0) return;
  ctx.save(); ctx.globalAlpha *= alpha;
  const f0 = `600 13px ${FONT.sans}`, f1 = `italic 12.5px ${FONT.serif}`;
  let tw = textW(lines[0], f0); lines.slice(1).forEach((l) => { tw = Math.max(tw, textW(l, f1)); });
  const sx = align === 'left' ? x + tw + 8 : x - tw - 8;
  for (const t of targets) {
    line(sx, y + 7, t[0], t[1], ink(0.5), 0.9);
    circle(t[0], t[1], 2.2, C.ink);
  }
  lines.forEach((l, i) => text(l, x, y + i * 16, i === 0 ? f0 : f1, i === 0 ? C.ink : ink(0.72), align));
  ctx.restore();
}

// ------------------------------------------------------------------ props
// Punched paper tape along a polyline. Columns of four data holes and a feed
// hole; used ranges at either end are blank, as erased pad is zeros.
class Tape {
  constructor(pts, width = 18, seed = 1, col = 5.2) {
    this.pts = pts; this.width = width; this.col = col; this.cum = [0];
    for (let i = 1; i < pts.length; i++) this.cum.push(this.cum[i - 1] + Math.hypot(pts[i][0] - pts[i - 1][0], pts[i][1] - pts[i - 1][1]));
    this.L = this.cum[this.cum.length - 1];
    this.n = Math.floor(this.L / col);
    this.bits = bitsOf(this.n * 4, seed);
  }
  at(s) {
    s = clamp(s, 0, this.L);
    let i = 1; while (i < this.cum.length - 1 && this.cum[i] < s) i++;
    const t = (s - this.cum[i - 1]) / (this.cum[i] - this.cum[i - 1] || 1);
    const a = this.pts[i - 1], b = this.pts[i];
    const tx = b[0] - a[0], ty = b[1] - a[1], l = Math.hypot(tx, ty) || 1;
    return { x: lerp(a[0], b[0], t), y: lerp(a[1], b[1], t), nx: -ty / l, ny: tx / l, tx: tx / l, ty: ty / l };
  }
  strip(s0, s1, fill, stroke) {
    if (s1 - s0 < 0.01) return;
    const n = Math.max(2, Math.ceil((s1 - s0) / 6)), L = [], R = [], w = this.width / 2;
    for (let i = 0; i <= n; i++) { const q = this.at(lerp(s0, s1, i / n)); L.push([q.x + q.nx * w, q.y + q.ny * w]); R.push([q.x - q.nx * w, q.y - q.ny * w]); }
    ctx.beginPath(); ctx.moveTo(L[0][0], L[0][1]);
    for (const p of L.slice(1)) ctx.lineTo(p[0], p[1]);
    for (const p of R.reverse()) ctx.lineTo(p[0], p[1]);
    ctx.closePath();
    if (fill) { ctx.fillStyle = fill; ctx.fill(); }
    if (stroke) { ctx.strokeStyle = stroke; ctx.lineWidth = 0.8; ctx.stroke(); }
  }
  draw(usedA = 0, usedB = 0, o = {}) {
    const { reveal = 1, alpha = 1, tint } = o;
    const end = this.L * reveal, a0 = Math.min(usedA, end), b0 = Math.min(end, this.L - usedB);
    ctx.save(); ctx.globalAlpha *= alpha;
    const edge = css(C.tapeEdge, 0.9);
    this.strip(0, a0, C.blank, edge);
    if (b0 < end) this.strip(b0, end, C.blank, edge);
    this.strip(a0, b0, tint || C.tape, edge);
    const w = this.width, rows = [-0.32, -0.15, 0.15, 0.32];
    for (let k = 0; k < this.n; k++) {
      const s = (k + 0.5) * this.col;
      if (s < a0 || s > b0) continue;
      const q = this.at(s);
      ctx.fillStyle = C.hole;
      for (let r = 0; r < 4; r++) if (this.bits[k * 4 + r]) { ctx.beginPath(); ctx.arc(q.x + q.nx * rows[r] * w, q.y + q.ny * rows[r] * w, w * 0.065, 0, TAU); ctx.fill(); }
      ctx.fillStyle = 'rgba(59,51,38,0.45)'; ctx.beginPath(); ctx.arc(q.x, q.y, w * 0.035, 0, TAU); ctx.fill();
    }
    ctx.restore();
  }
  glow(s, len, color = C.gold, alpha = 0.6) { if (alpha > 0) this.strip(clamp(s - len, 0, this.L), clamp(s, 0, this.L), css(color, alpha)); }
}
// A reel of tape seen face on.
function reel(x, y, r, o = {}) {
  const { turn = 0, fill = 0.8, color = C.brass } = o;
  shadowOn(2, 3, 0.18); circle(x, y, r, css(shade(color, 1.25))); shadowOff();
  circle(x, y, r, null, ink(0.5), 1);
  circle(x, y, lerp(r * 0.32, r * 0.94, fill), css(C.tape), css(C.tapeEdge), 0.8);
  for (let i = 0; i < 3; i++) { const a = turn + (i * TAU) / 3; circle(x + Math.cos(a) * r * 0.2, y + Math.sin(a) * r * 0.2, r * 0.07, ink(0.55)); }
  circle(x, y, r * 0.3, null, ink(0.4), 0.8);
  circle(x, y, r * 0.06, C.ink);
}
function waxSeal(x, y, r, o = {}) {
  const { color = C.vermilion, glyph = '', alpha = 1, rot = 0 } = o;
  if (alpha <= 0 || r <= 0) return;
  ctx.save(); ctx.globalAlpha *= alpha; ctx.translate(x, y); ctx.rotate(rot);
  shadowOn(1.5, 2, 0.25);
  ctx.beginPath();
  for (let i = 0; i <= 40; i++) { const a = (i / 40) * TAU, rr2 = r * (1 + 0.06 * Math.sin(a * 7) + 0.03 * Math.sin(a * 13)); i ? ctx.lineTo(Math.cos(a) * rr2, Math.sin(a) * rr2) : ctx.moveTo(Math.cos(a) * rr2, Math.sin(a) * rr2); }
  ctx.fillStyle = color; ctx.fill(); shadowOff();
  circle(0, 0, r * 0.7, null, css(shade(color, 0.72), 0.9), Math.max(1, r * 0.09));
  circle(0, 0, r * 0.7, null, 'rgba(255,240,225,0.35)', Math.max(0.6, r * 0.03));
  if (glyph) text(glyph, 0, 0.5, `700 ${r * 0.62}px ${FONT.serif}`, 'rgba(255,240,225,0.9)', 'center');
  ctx.restore();
}
function rubberStamp(x, y, label, o = {}) {
  const { color = C.green, angle = -0.12, s = 1, alpha = 1, size = 17, fill = 'rgba(251,246,234,0.9)' } = o;
  if (alpha <= 0) return;
  ctx.save(); ctx.translate(x, y); ctx.rotate(angle); ctx.scale(s, s); ctx.globalAlpha *= alpha;
  const w = textW(label, `800 ${size}px ${FONT.sans}`, size * 0.25) + size * 1.6, h = size * 1.75;
  fillRR(-w / 2, -h / 2, w, h, 5, fill, color, 3);
  fillRR(-w / 2 + 4, -h / 2 + 4, w - 8, h - 8, 3, null, color, 1);
  text(label, size * 0.12, 1, `800 ${size}px ${FONT.sans}`, color, 'center', 'middle', size * 0.25);
  ctx.restore();
}
function padlock(x, y, s, o = {}) {
  const { open = 0, color = C.brass, broken = 0, label, alpha = 1 } = o;
  ctx.save(); ctx.globalAlpha *= alpha; ctx.translate(x, y); ctx.scale(s, s);
  // shackle: lifts and swings open
  ctx.save(); ctx.translate(11, -14 - 10 * clamp(open * 2)); ctx.rotate(-1.1 * clamp(open * 2 - 1));
  ctx.lineWidth = 6; ctx.strokeStyle = css(shade('#9AA3A8', 0.85)); ctx.lineCap = 'butt';
  ctx.beginPath(); ctx.moveTo(-22, 14); ctx.lineTo(-22, 0); ctx.arc(-11, 0, 11, Math.PI, 0); ctx.lineTo(0, 14); ctx.stroke();
  ctx.lineWidth = 1.6; ctx.strokeStyle = 'rgba(255,255,255,0.45)'; ctx.beginPath(); ctx.arc(-11, 0, 11, Math.PI * 1.1, Math.PI * 1.45); ctx.stroke();
  ctx.restore();
  // body
  shadowOn(2, 3, 0.22);
  ctx.save(); if (broken) { ctx.rotate(0.25 * broken); ctx.translate(4 * broken, 8 * broken); }
  fillRR(-20, -14, 40, 32, 5, color); shadowOff();
  fillRR(-20, -14, 40, 32, 5, null, ink(0.55), 1);
  fillRR(-17, -11, 34, 5, 2, css(shade(color, 1.3), 0.8));
  circle(0, 0, 4.2, C.ink); ctx.fillStyle = C.ink; ctx.fillRect(-1.6, 1, 3.2, 8);
  ctx.restore();
  ctx.restore();
  if (label) text(label, x, y + 28 * s, `600 ${11}px ${FONT.sans}`, ink(0.75), 'center', 'top');
}
// A glass cloche; crack grows from 0 to 1, shatter from 0 to 1.
function bellJar(x, y, w, h, o = {}) {
  const { crack = 0, shatter = 0, seed = 3 } = o;
  const r = rng(seed);
  if (shatter > 0) {
    // shards falling
    for (let i = 0; i < 14; i++) {
      const sx = x + (r() - 0.5) * w * 0.9, sy = y - h * (0.2 + r() * 0.7);
      const fx = sx + (r() - 0.5) * 60 * shatter, fy = sy + (y - sy) * ein(shatter) * 1.05 + r() * 6;
      ctx.save(); ctx.translate(fx, Math.min(fy, y + 4)); ctx.rotate(r() * 3 * shatter);
      ctx.globalAlpha *= 1 - seg(shatter, 0.6, 1);
      ctx.beginPath(); ctx.moveTo(-6, -4); ctx.lineTo(7, -2); ctx.lineTo(1, 7); ctx.closePath();
      ctx.fillStyle = 'rgba(200,224,222,0.55)'; ctx.fill(); ctx.strokeStyle = 'rgba(80,110,112,0.6)'; ctx.lineWidth = 0.8; ctx.stroke();
      ctx.restore();
    }
    return;
  }
  ctx.save();
  ctx.beginPath(); ctx.moveTo(x - w / 2, y); ctx.lineTo(x - w / 2, y - h + w / 2); ctx.arc(x, y - h + w / 2, w / 2, Math.PI, 0); ctx.lineTo(x + w / 2, y); ctx.closePath();
  ctx.fillStyle = 'rgba(200,224,222,0.22)'; ctx.fill();
  ctx.strokeStyle = 'rgba(70,104,106,0.75)'; ctx.lineWidth = 1.3; ctx.stroke();
  // knob and highlights
  circle(x, y - h - 4, 5, 'rgba(200,224,222,0.6)', 'rgba(70,104,106,0.75)', 1.2);
  ctx.strokeStyle = 'rgba(255,255,255,0.75)'; ctx.lineWidth = 2.2; ctx.lineCap = 'round';
  ctx.beginPath(); ctx.arc(x, y - h + w / 2, w / 2 - 7, Math.PI * 1.15, Math.PI * 1.38); ctx.stroke();
  ctx.beginPath(); ctx.moveTo(x - w / 2 + 7, y - h + w / 2 + 6); ctx.lineTo(x - w / 2 + 7, y - 14); ctx.stroke();
  if (crack > 0) {
    ctx.strokeStyle = 'rgba(40,52,60,0.85)'; ctx.lineWidth = 1;
    const ox = x + w * 0.12, oy = y - h * 0.62;
    for (let k = 0; k < 6; k++) {
      let a = r() * TAU, px = ox, py = oy;
      ctx.beginPath(); ctx.moveTo(px, py);
      const steps = 6;
      for (let i = 0; i < steps * crack; i++) { a += (r() - 0.5) * 0.9; px += Math.cos(a) * w * 0.08; py += Math.sin(a) * w * 0.08; ctx.lineTo(px, py); }
      ctx.stroke();
    }
  }
  // base
  fillRR(x - w / 2 - 8, y - 2, w + 16, 9, 3, '#6B4F33', ink(0.5), 0.8);
  ctx.restore();
}
function gear(x, y, r, teeth, angle, color = C.brass) {
  ctx.save(); ctx.translate(x, y); ctx.rotate(angle);
  ctx.beginPath();
  for (let i = 0; i < teeth * 2; i++) {
    const a0 = (i / (teeth * 2)) * TAU, a1 = ((i + 1) / (teeth * 2)) * TAU, rad = i % 2 ? r : r * 1.18;
    ctx.lineTo(Math.cos(a0) * rad, Math.sin(a0) * rad); ctx.lineTo(Math.cos(a1) * rad, Math.sin(a1) * rad);
  }
  ctx.closePath(); ctx.fillStyle = color; ctx.fill(); ctx.strokeStyle = ink(0.5); ctx.lineWidth = 0.8; ctx.stroke();
  circle(0, 0, r * 0.35, C.paper, ink(0.5), 0.8);
  ctx.restore();
}
function die(x, y, s, v, angle = 0, color = '#FBF6EA') {
  ctx.save(); ctx.translate(x, y); ctx.rotate(angle);
  shadowOn(1.5, 2, 0.22); fillRR(-s / 2, -s / 2, s, s, s * 0.18, color); shadowOff();
  fillRR(-s / 2, -s / 2, s, s, s * 0.18, null, ink(0.6), 1);
  const P = { 1: [[0, 0]], 2: [[-1, -1], [1, 1]], 3: [[-1, -1], [0, 0], [1, 1]], 4: [[-1, -1], [1, -1], [-1, 1], [1, 1]], 5: [[-1, -1], [1, -1], [0, 0], [-1, 1], [1, 1]], 6: [[-1, -1], [1, -1], [-1, 0], [1, 0], [-1, 1], [1, 1]] }[v];
  for (const [a, b] of P) circle(a * s * 0.26, b * s * 0.26, s * 0.085, C.ink);
  ctx.restore();
}
function keyIcon(x, y, s, color = C.gold, angle = 0) {
  ctx.save(); ctx.translate(x, y); ctx.rotate(angle); ctx.scale(s, s);
  shadowOn(1, 1.5, 0.2);
  ctx.fillStyle = color; ctx.beginPath(); ctx.arc(-9, 0, 6, 0, TAU); ctx.fill();
  ctx.fillRect(-4, -1.8, 16, 3.6); ctx.fillRect(7, 1.8, 2.5, 4); ctx.fillRect(11, 1.8, 2, 3);
  shadowOff(); circle(-9, 0, 2.2, C.paper);
  ctx.restore();
}

// Cheques and receipts, drawn in a local box of w x h.
function chequeFace(w, h, o = {}) {
  const { payee = 'Bob', amount = '25.00', no = 'No. 7', sig = 'Alice', reveal = 1, stub = false } = o;
  fillRR(0, 0, w, h, 2, C.card, ink(0.55), 0.9);
  ctx.save(); ctx.beginPath(); ctx.rect(0, 0, w, h); ctx.clip();
  ctx.strokeStyle = 'rgba(44,107,102,0.4)'; ctx.lineWidth = 0.6;
  for (let k = 0; k < 3; k++) { ctx.beginPath(); for (let u = 4; u <= w - 4; u += 1.5) { const v = h * 0.08 + k * 1.5 + 1.5 * Math.sin(u * 0.33 + k * 2.1); u === 4 ? ctx.moveTo(u, v) : ctx.lineTo(u, v); } ctx.stroke(); }
  ctx.restore();
  const k = h / 100;
  if (stub) {
    text('COUNTERFOIL', w / 2, 22 * k, `600 ${6.5 * k}px ${FONT.sans}`, ink(0.75), 'center', 'middle', 1.1 * k);
    text(no, 8 * k, 36 * k, `500 ${8 * k}px ${FONT.sans}`, ink(0.6));
    text('to', 8 * k, 55 * k, `italic ${9 * k}px ${FONT.serif}`, ink(0.6));
    if (reveal > 0) { text(payee, 20 * k, 53 * k, `${24 * k}px ${FONT.script}`, '#27406B'); text(amount, w / 2, 78 * k, `600 ${12 * k}px ${FONT.sans}`, '#27406B', 'center'); }
    return;
  }
  text(no, w - 9 * k, 20 * k, `500 ${8 * k}px ${FONT.sans}`, ink(0.6), 'right');
  text('Pay', 9 * k, 46 * k, `italic ${11 * k}px ${FONT.serif}`, ink(0.65));
  line(30 * k, 52 * k, w - 58 * k, 52 * k, ink(0.3), 0.7);
  fillRR(w - 52 * k, 34 * k, 43 * k, 20 * k, 1, null, ink(0.45), 0.7);
  line(w - 92 * k, 90 * k, w - 9 * k, 90 * k, ink(0.3), 0.7);
  ctx.save(); ctx.beginPath(); ctx.rect(0, 0, w * clamp(reveal * 1.2), h); ctx.clip();
  text(payee, 34 * k, 43 * k, `${29 * k}px ${FONT.script}`, '#27406B');
  text(amount, w - 30.5 * k, 44.5 * k, `600 ${12 * k}px ${FONT.sans}`, '#27406B', 'center');
  text(sig, w - 50 * k, 80 * k, `${24 * k}px ${FONT.script}`, '#27406B', 'center');
  ctx.restore();
}
function noiseCard(w, h, seed, o = {}) {
  const { sealed = true } = o;
  fillRR(0, 0, w, h, 2, C.tape, css(C.tapeEdge), 0.9);
  const r = rng(seed), cols = Math.floor(w / 6), rows = Math.floor(h / 6.5);
  ctx.fillStyle = 'rgba(59,51,38,0.85)';
  for (let c = 0; c < cols; c++) for (let k = 0; k < rows; k++) if (r() < 0.5) { ctx.beginPath(); ctx.arc(5 + c * ((w - 10) / (cols - 1)), 5 + k * ((h - 10) / (rows - 1)), Math.min(w, h) * 0.03, 0, TAU); ctx.fill(); }
  if (sealed) waxSeal(w - h * 0.25, h - h * 0.25, h * 0.17, { glyph: '' });
}

// ------------------------------------------------------------- characters
// Paper-doll figures: feet at (x, y), about 120px tall at s = 1.
const PEOPLE = {
  alice: { coat: '#2C6B66', skin: '#C98E6A', hair: '#3A2A20', style: 'bob' },
  bob: { coat: '#C99A3B', skin: '#7E5238', hair: '#22170F', style: 'bowler' },
  eve: { coat: '#6E5E92', skin: '#E7C3A0', hair: '#8A4B2A', style: 'fedora' },
  mallory: { coat: '#3B3B46', skin: '#D8A57F', hair: '#1D1D22', style: 'tophat' },
  clerk: { coat: '#26344D', skin: '#B9835C', hair: '#2B2119', style: 'visor' },
  clerk2: { coat: '#26344D', skin: '#EAC8A6', hair: '#6B4A2E', style: 'visor' },
  clerk3: { coat: '#26344D', skin: '#8A5A3C', hair: '#1E1612', style: 'visor' },
  clerk4: { coat: '#26344D', skin: '#D9AE87', hair: '#B98B52', style: 'visor' },
  judge: { coat: '#1F1F27', skin: '#B07A55', hair: '#F2EEE6', style: 'wig' },
  courier: { coat: '#A6533F', skin: '#E0B48E', hair: '#3A2A20', style: 'cap' },
  custodian: { coat: '#41608F', skin: '#CFA07A', hair: '#4A3426', style: 'tophat' },
};
function person(x, y, s, who, o = {}) {
  const P = typeof who === 'string' ? PEOPLE[who] : who;
  const { armL = 0.15, armR = -0.15, alpha = 1, gray = 0, hold, tilt = 0, flip = false, look = 0, bob = 0 } = o;
  const col = (c) => css(mix(c, '#A39F96', gray * 0.8));
  ctx.save(); ctx.globalAlpha *= alpha; ctx.translate(x, y - bob); ctx.scale(flip ? -s : s, s); ctx.rotate(tilt);
  shadowOn(2, 3, 0.18);
  // legs
  ctx.fillStyle = col('#2A2622');
  fillRR(-12, -40, 10, 40, 3, col('#2A2622')); fillRR(2, -40, 10, 40, 3, col('#2A2622'));
  fillRR(-15, -4, 14, 5, 2, col('#141210')); fillRR(1, -4, 14, 5, 2, col('#141210'));
  // arms behind coat edge
  const arm = (side, ang) => {
    ctx.save(); ctx.translate(side * 20, -88); ctx.rotate(ang);
    fillRR(-5, 0, 10, 42, 5, col(shade(P.coat, 0.82)));
    circle(0, 44, 5.5, col(P.skin));
    if (hold && hold.side === side) { ctx.translate(0, 46); hold.draw(); }
    ctx.restore();
  };
  arm(-1, armL);
  // coat
  ctx.beginPath(); ctx.moveTo(-21, -92); ctx.lineTo(21, -92); ctx.lineTo(27, -36); ctx.quadraticCurveTo(0, -31, -27, -36); ctx.closePath();
  ctx.fillStyle = col(P.coat); ctx.fill();
  shadowOff();
  ctx.strokeStyle = 'rgba(0,0,0,0.25)'; ctx.lineWidth = 1; ctx.beginPath(); ctx.moveTo(0, -90); ctx.lineTo(0, -36); ctx.stroke();
  if (P.style === 'visor') { ctx.fillStyle = col('#F3ECDD'); ctx.beginPath(); ctx.moveTo(-8, -92); ctx.lineTo(8, -92); ctx.lineTo(0, -70); ctx.fill(); fillRR(-2, -86, 4, 12, 1, col('#A6533F')); }
  if (P.style === 'wig') { ctx.fillStyle = col('#F3ECDD'); ctx.beginPath(); ctx.moveTo(-6, -92); ctx.lineTo(6, -92); ctx.lineTo(0, -82); ctx.fill(); }
  arm(1, armR);
  // head
  shadowOn(1.5, 2, 0.16);
  fillRR(-5, -100, 10, 10, 3, col(P.skin));
  circle(0, -112, 14, col(P.skin));
  shadowOff();
  // hair and hats
  ctx.fillStyle = col(P.hair);
  const hx = look * 2;
  if (P.style === 'bob') { ctx.beginPath(); ctx.arc(0, -114, 15.5, Math.PI * 0.92, Math.PI * 2.08); ctx.lineTo(16, -100); ctx.lineTo(10, -102); ctx.lineTo(10, -112); ctx.quadraticCurveTo(0, -120, -10, -112); ctx.lineTo(-10, -102); ctx.lineTo(-16, -100); ctx.closePath(); ctx.fill(); }
  if (P.style === 'bowler') { circle(0, -116, 13, col(P.hair)); ctx.fillStyle = col('#1E1B18'); ctx.beginPath(); ctx.ellipse(0, -121, 19, 4, 0, 0, TAU); ctx.fill(); ctx.beginPath(); ctx.arc(0, -122, 12, Math.PI, 0); ctx.fill(); }
  if (P.style === 'fedora') { ctx.beginPath(); ctx.arc(0, -114, 14.5, Math.PI * 0.95, Math.PI * 2.05); ctx.fill(); ctx.fillStyle = col('#4A3F63'); ctx.beginPath(); ctx.ellipse(0, -122, 22, 4.5, -0.06, 0, TAU); ctx.fill(); fillRR(-12, -138, 24, 16, 5, col('#4A3F63')); fillRR(-12, -126, 24, 3.5, 1, col('#2A2340')); }
  if (P.style === 'tophat') { ctx.beginPath(); ctx.arc(0, -114, 14.5, Math.PI * 0.95, Math.PI * 2.05); ctx.fill(); ctx.fillStyle = col('#16161B'); ctx.beginPath(); ctx.ellipse(0, -123, 20, 4, 0, 0, TAU); ctx.fill(); fillRR(-11, -150, 22, 28, 2, col('#16161B')); fillRR(-11, -129, 22, 4, 1, col('#7A2E22')); }
  if (P.style === 'visor') {
    ctx.beginPath(); ctx.arc(0, -114, 14.5, Math.PI * 0.95, Math.PI * 2.05); ctx.fill();
    fillRR(-15, -125, 30, 5, 2, 'rgba(46,122,85,0.95)');
    ctx.fillStyle = 'rgba(62,150,104,0.78)'; ctx.beginPath(); ctx.moveTo(-16, -121); ctx.lineTo(16, -121); ctx.lineTo(23, -113); ctx.lineTo(-23, -113); ctx.closePath(); ctx.fill();
    ctx.strokeStyle = 'rgba(30,80,56,0.9)'; ctx.lineWidth = 0.8; ctx.stroke();
  }
  if (P.style === 'wig') { for (let i = -1; i <= 1; i += 2) for (let k = 0; k < 3; k++) circle(i * 15, -114 + k * 8, 6, col('#F3ECDD'), ink(0.25), 0.6); circle(0, -122, 13, col('#F3ECDD'), ink(0.25), 0.6); }
  if (P.style === 'cap') { ctx.beginPath(); ctx.arc(0, -114, 14.5, Math.PI * 0.95, Math.PI * 2.05); ctx.fill(); ctx.fillStyle = col('#5B2A20'); ctx.beginPath(); ctx.arc(0, -118, 14, Math.PI, 0); ctx.fill(); fillRR(0, -120, 20, 4, 2, col('#5B2A20')); }
  // eyes
  ctx.fillStyle = col('#1D1A16');
  circle(-5 + hx, -111, 1.6, col('#1D1A16')); circle(5 + hx, -111, 1.6, col('#1D1A16'));
  if (P.style === 'tophat' && who === 'mallory') { fillRR(-11 + hx, -115, 22, 7, 3, col('#16161B')); circle(-5 + hx, -111.5, 1.7, col('#F3ECDD')); circle(5 + hx, -111.5, 1.7, col('#F3ECDD')); }
  ctx.restore();
}
function magnifier(r = 9) { // drawn in hand space
  ctx.save(); ctx.rotate(-0.6);
  fillRR(-2, 0, 4, 14, 2, '#5B3A22');
  circle(0, -r, r, 'rgba(220,236,236,0.55)', '#3A3A3A', 2.4);
  ctx.restore();
}

// ------------------------------------------------------ 5x7 bitmap font
const GLYPH = {
  A: ['01110', '10001', '10001', '11111', '10001', '10001', '10001'], B: ['11110', '10001', '10001', '11110', '10001', '10001', '11110'],
  C: ['01111', '10000', '10000', '10000', '10000', '10000', '01111'], D: ['11110', '10001', '10001', '10001', '10001', '10001', '11110'],
  E: ['11111', '10000', '10000', '11110', '10000', '10000', '11111'], F: ['11111', '10000', '10000', '11110', '10000', '10000', '10000'],
  G: ['01111', '10000', '10000', '10111', '10001', '10001', '01111'], H: ['10001', '10001', '10001', '11111', '10001', '10001', '10001'],
  I: ['11111', '00100', '00100', '00100', '00100', '00100', '11111'], K: ['10001', '10010', '10100', '11000', '10100', '10010', '10001'],
  L: ['10000', '10000', '10000', '10000', '10000', '10000', '11111'], M: ['10001', '11011', '10101', '10101', '10001', '10001', '10001'],
  N: ['10001', '11001', '10101', '10011', '10001', '10001', '10001'], O: ['01110', '10001', '10001', '10001', '10001', '10001', '01110'],
  P: ['11110', '10001', '10001', '11110', '10000', '10000', '10000'], R: ['11110', '10001', '10001', '11110', '10100', '10010', '10001'],
  S: ['01111', '10000', '10000', '01110', '00001', '00001', '11110'], T: ['11111', '00100', '00100', '00100', '00100', '00100', '00100'],
  U: ['10001', '10001', '10001', '10001', '10001', '10001', '01110'], V: ['10001', '10001', '10001', '10001', '10001', '01010', '00100'],
  W: ['10001', '10001', '10001', '10101', '10101', '10101', '01010'], Y: ['10001', '10001', '01010', '00100', '00100', '00100', '00100'],
  0: ['01110', '10011', '10101', '10101', '11001', '10001', '01110'], 1: ['00100', '01100', '00100', '00100', '00100', '00100', '01110'],
  2: ['01110', '10001', '00001', '00010', '00100', '01000', '11111'], 3: ['11110', '00001', '00001', '01110', '00001', '00001', '11110'],
  4: ['00010', '00110', '01010', '10010', '11111', '00010', '00010'], 5: ['11111', '10000', '11110', '00001', '00001', '10001', '01110'],
  7: ['11111', '00001', '00010', '00100', '01000', '01000', '01000'], 9: ['01110', '10001', '10001', '01111', '00001', '00001', '01110'],
  ' ': ['00000', '00000', '00000', '00000', '00000', '00000', '00000'],
};
// A bitmap of `cols` x `rows` with each [string, col, row] line stamped in.
function bitmap(cols, rows, lines) {
  const g = Array.from({ length: rows }, () => new Array(cols).fill(0));
  for (const [s, c0, r0] of lines) {
    [...s].forEach((ch, i) => {
      const gl = GLYPH[ch] || GLYPH[' '];
      for (let r = 0; r < 7; r++) for (let c = 0; c < 5; c++) if (gl[r][c] === '1') { const x = c0 + i * 6 + c, y = r0 + r; if (y < rows && x < cols) g[y][x] = 1; }
    });
  }
  return g;
}
function bitGrid(x, y, cols, rows, cell, bit, o = {}) {
  const { on = C.ink, off = C.card, gap = 1, alpha = 1, frame = true } = o;
  if (alpha <= 0) return;
  ctx.save(); ctx.globalAlpha *= alpha;
  if (frame) { shadowOn(2, 3, 0.16); fillRR(x - 4, y - 4, cols * cell + 8, rows * cell + 8, 3, off); shadowOff(); fillRR(x - 4, y - 4, cols * cell + 8, rows * cell + 8, 3, null, ink(0.45), 0.9); }
  for (let r = 0; r < rows; r++) for (let c = 0; c < cols; c++) {
    const v = bit(c, r);
    if (!v) continue;
    ctx.fillStyle = typeof v === 'string' ? v : on;
    ctx.fillRect(x + c * cell + gap / 2, y + r * cell + gap / 2, cell - gap, cell - gap);
  }
  ctx.restore();
}

// ------------------------------------------------------------- 3D camera
const cam = {};
const V3 = (x, y, z) => ({ x, y, z });
const add3 = (a, b) => V3(a.x + b.x, a.y + b.y, a.z + b.z);
const sub3 = (a, b) => V3(a.x - b.x, a.y - b.y, a.z - b.z);
const mul3 = (a, k) => V3(a.x * k, a.y * k, a.z * k);
const dot3 = (a, b) => a.x * b.x + a.y * b.y + a.z * b.z;
const cross3 = (a, b) => V3(a.y * b.z - a.z * b.y, a.z * b.x - a.x * b.z, a.x * b.y - a.y * b.x);
const norm3 = (a) => { const l = Math.hypot(a.x, a.y, a.z) || 1; return V3(a.x / l, a.y / l, a.z / l); };
const lerp3 = (a, b, t) => V3(lerp(a.x, b.x, t), lerp(a.y, b.y, t), lerp(a.z, b.z, t));
function setCam(p) {
  const y = (p.yaw * Math.PI) / 180, e = (p.el * Math.PI) / 180;
  const pos = V3(p.target.x + p.dist * Math.sin(y) * Math.cos(e), p.target.y + p.dist * Math.sin(e), p.target.z + p.dist * Math.cos(y) * Math.cos(e));
  const f = norm3(sub3(p.target, pos)), r = norm3(cross3(f, V3(0, 1, 0))), u = cross3(r, f);
  Object.assign(cam, { pos, f, r, u, focal: H / 2 / Math.tan((p.fov * Math.PI) / 360), cx: p.cx ?? W / 2, cy: p.cy ?? H / 2 });
}
function P3(p) { const d = sub3(p, cam.pos), z = dot3(d, cam.f); return { x: cam.cx + (cam.focal * dot3(d, cam.r)) / z, y: cam.cy - (cam.focal * dot3(d, cam.u)) / z, z }; }
const pxPer = (p) => cam.focal / dot3(sub3(p, cam.pos), cam.f);
function poly3(pts, fill, stroke, lw = 0.8) {
  const q = pts.map(P3); ctx.beginPath(); ctx.moveTo(q[0].x, q[0].y); for (const p of q.slice(1)) ctx.lineTo(p.x, p.y); ctx.closePath();
  if (fill) { ctx.fillStyle = fill; ctx.fill(); } if (stroke) { ctx.strokeStyle = stroke; ctx.lineWidth = lw; ctx.lineJoin = 'round'; ctx.stroke(); }
}
function box3(cx, y0, cz, w, h, d, col, o = {}) {
  const x0 = cx - w / 2, x1 = cx + w / 2, z0 = cz - d / 2, z1 = cz + d / 2, y1 = y0 + h, a = o.alpha ?? 1;
  const faces = [
    { name: 'back', n: V3(0, 0, -1), k: 0.7, pts: [V3(x1, y0, z0), V3(x0, y0, z0), V3(x0, y1, z0), V3(x1, y1, z0)] },
    { name: 'left', n: V3(-1, 0, 0), k: 0.86, pts: [V3(x0, y0, z0), V3(x0, y0, z1), V3(x0, y1, z1), V3(x0, y1, z0)] },
    { name: 'right', n: V3(1, 0, 0), k: 0.64, pts: [V3(x1, y0, z1), V3(x1, y0, z0), V3(x1, y1, z0), V3(x1, y1, z1)] },
    { name: 'front', n: V3(0, 0, 1), k: 0.8, pts: [V3(x0, y0, z1), V3(x1, y0, z1), V3(x1, y1, z1), V3(x0, y1, z1)] },
    { name: 'top', n: V3(0, 1, 0), k: 1, pts: [V3(x0, y1, z0), V3(x1, y1, z0), V3(x1, y1, z1), V3(x0, y1, z1)] },
  ];
  for (const f of faces) {
    const c = f.pts.reduce((s, p) => add3(s, mul3(p, 0.25)), V3(0, 0, 0));
    if (dot3(f.n, sub3(cam.pos, c)) <= 0) continue;
    const fill = f.name === 'top' ? (o.top || shade(col, 1.18)) : shade(col, f.k);
    poly3(f.pts, css(fill, a), o.edge === false ? null : ink(0.5 * a), 0.7);
    if (o.paint) o.paint(f, c);
  }
}
// Draw in a local 2D frame on a 3D plane: origin at c3, one unit along ux3 / vy3.
function onPlane(c3, ux3, vy3, hu, hv, fn) {
  const pc = P3(c3), pu1 = P3(add3(c3, mul3(ux3, hu))), pu0 = P3(add3(c3, mul3(ux3, -hu))), pv1 = P3(add3(c3, mul3(vy3, hv))), pv0 = P3(add3(c3, mul3(vy3, -hv)));
  ctx.save();
  ctx.setTransform(SS * (pu1.x - pu0.x) / (2 * hu), SS * (pu1.y - pu0.y) / (2 * hu), SS * (pv1.x - pv0.x) / (2 * hv), SS * (pv1.y - pv0.y) / (2 * hv), SS * pc.x, SS * pc.y);
  fn(); ctx.restore();
}

// ----------------------------------------------------------- the plate
function guilloche(x, y, r, color = ink(0.35)) {
  ctx.save(); ctx.strokeStyle = color; ctx.lineWidth = 0.5;
  for (let k = 0; k < 3; k++) {
    ctx.beginPath();
    for (let i = 0; i <= 240; i++) { const a = (i / 240) * TAU, rr2 = r * (0.62 + 0.38 * Math.cos(7 * a + k * 0.9)); i ? ctx.lineTo(x + Math.cos(a) * rr2, y + Math.sin(a) * rr2) : ctx.moveTo(x + Math.cos(a) * rr2, y + Math.sin(a) * rr2); }
    ctx.stroke();
  }
  ctx.restore();
}
const ROMAN = ['', 'I', 'II', 'III', 'IV', 'V', 'VI', 'VII', 'VIII', 'IX', 'X'];
const CAPTION_TOP = 543; // the caption band, kept clear of scene content
function plateChrome(meta, t, capAlpha) {
  // frame
  ctx.strokeStyle = ink(0.4); ctx.lineWidth = 0.7; ctx.strokeRect(9.5, 9.5, W - 19, H - 19);
  ctx.strokeStyle = ink(0.85); ctx.lineWidth = 1.6; ctx.strokeRect(14, 14, W - 28, H - 28);
  for (const [x, y] of [[14, 14], [W - 14, 14], [14, H - 14], [W - 14, H - 14]]) { circle(x, y, 7.5, C.paper, ink(0.85), 1.2); guilloche(x, y, 5.5, ink(0.6)); }
  // title block
  text(`COUNTERFOIL  ·  PLATE ${ROMAN[meta.plate]}`, 36, 40, `500 11px ${FONT.didot}`, ink(0.62), 'left', 'middle', 3.2);
  text(meta.title, 35, 66, `italic 25px ${FONT.serif}`, C.ink, 'left');
  // steps
  const caps = meta.captions;
  let cur = 0; caps.forEach(([s], i) => { if (t >= s) cur = i; });
  for (let i = 0; i < caps.length; i++) {
    const x = W - 38 - (caps.length - 1 - i) * 22, y = 40;
    if (i === cur) { circle(x, y, 8, C.ink); text(String(i + 1), x, y + 0.5, `700 9.5px ${FONT.sans}`, C.paper, 'center'); }
    else { circle(x, y, 8, null, i < cur ? ink(0.55) : ink(0.22), 1); text(String(i + 1), x, y + 0.5, `600 9px ${FONT.sans}`, i < cur ? ink(0.7) : ink(0.3), 'center'); }
  }
  // caption
  const [s, msg] = caps[cur];
  const next = cur + 1 < caps.length ? caps[cur + 1][0] : Infinity;
  const a = capAlpha ?? (t < 0.3 && cur === 0 ? 1 : Math.min(seg(t, s, s + 0.3), 1 - seg(t, next - 0.25, next)));
  withAlpha(a, () => {
    const f = `18px ${FONT.serif}`, tw = textW(msg, f), x0 = W / 2 - (tw + 32) / 2;
    circle(x0 + 10, H - 40, 10.5, C.ink); text(String(cur + 1), x0 + 10, H - 39.5, `700 11px ${FONT.sans}`, C.paper, 'center');
    text(msg, x0 + 32, H - 39, f, C.ink);
  });
}

// --------------------------------------------------------------- runner
// plate = { plate, title, captions: [[t, text]...], dur, reset, scene(t) }
// The loop ends with a page wipe from the state at dur - reset back to t = 0:
// a wipe changes one strip per frame, which a GIF stores far more cheaply
// than a crossfade, and two captions never overlap.
function runPlate(plate) {
  const reset = plate.reset ?? 0.9, dur = plate.dur;
  const offA = document.createElement('canvas'), offB = document.createElement('canvas');
  offA.width = offB.width = W * SS; offA.height = offB.height = H * SS;
  const frame = (canvas, t) => {
    ctx = canvas.getContext('2d'); ctx.setTransform(SS, 0, 0, SS, 0, 0);
    ctx.globalAlpha = 1; ctx.fillStyle = C.paper; ctx.fillRect(0, 0, W, H);
    ctx.save(); ctx.beginPath(); ctx.rect(15, 15, W - 30, H - 30); ctx.clip();
    plate.scene(t);
    ctx.restore();
    shadowOff(); ctx.globalAlpha = 1;
    plateChrome(plate, t);
  };
  function renderAt(t) {
    if (t < dur - reset) { frame(cv, t); return; }
    frame(offA, dur - reset); frame(offB, 0);
    ctx = cv.getContext('2d'); ctx.setTransform(1, 0, 0, 1, 0, 0);
    const c = seg(t, dur - reset, dur - 1 / FPS), k = eio(c), x = Math.round(k * W) * SS;
    ctx.drawImage(offA, 0, 0);
    ctx.save(); ctx.beginPath(); ctx.rect(0, 0, x, H * SS); ctx.clip(); ctx.drawImage(offB, 0, 0); ctx.restore();
    if (k > 0 && k < 1) {
      ctx.setTransform(SS, 0, 0, SS, 0, 0);
      ctx.fillStyle = 'rgba(70,50,24,0.12)'; ctx.fillRect(x / SS, 0, 6, H);
      line(x / SS, 0, x / SS, H, ink(0.45), 1);
    }
    // The caption band does not wipe: the old caption fades out, then the new one in.
    const b = [16, CAPTION_TOP, W - 32, H - 17 - CAPTION_TOP].map((v) => v * SS);
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.fillStyle = C.paper; ctx.fillRect(...b);
    ctx.globalAlpha = c < 0.5 ? 1 - eio(c * 2) : eio(c * 2 - 1);
    ctx.drawImage(c < 0.5 ? offA : offB, ...b, ...b);
    ctx.globalAlpha = 1;
  }
  window.FPS = FPS;
  window.plateReset = reset;
  window.frameCount = Math.round(dur * FPS);
  window.frameData = (i) => { renderAt(i / FPS); return cv.toDataURL('image/png'); };
  window.renderAt = renderAt;
  if (!location.search.includes('render')) {
    const t0 = performance.now();
    const tick = () => { renderAt(((performance.now() - t0) / 1000) % dur); requestAnimationFrame(tick); };
    requestAnimationFrame(tick);
  }
}

// ------------------------------------------------------------- scenery
// Paper-cut buildings for backdrops. kind: 'house' | 'bank' | 'block'.
function building(x, y, w, h, o = {}) {
  const { kind = 'block', color = '#E2D6BC', line = ink(0.22), label, windows = true, seed = 5 } = o;
  const r = rng(seed);
  ctx.save();
  shadowOn(3, 3, 0.1);
  if (kind === 'bank') {
    // steps, columns, entablature and pediment
    ctx.fillStyle = color; ctx.fillRect(x, y - h, w, h); shadowOff();
    ctx.strokeStyle = line; ctx.lineWidth = 0.9; ctx.strokeRect(x, y - h, w, h);
    ctx.beginPath(); ctx.moveTo(x - 10, y - h); ctx.lineTo(x + w / 2, y - h - w * 0.2); ctx.lineTo(x + w + 10, y - h); ctx.closePath();
    ctx.fillStyle = css(shade(color, 0.96)); ctx.fill(); ctx.stroke();
    ctx.fillStyle = css(shade(color, 0.93)); ctx.fillRect(x - 10, y - h, w + 20, 12); ctx.strokeRect(x - 10, y - h, w + 20, 12);
    const n = Math.max(4, Math.round(w / 34));
    for (let i = 0; i < n; i++) {
      const cx = x + 14 + (i * (w - 28)) / (n - 1);
      ctx.fillStyle = css(shade(color, 1.06)); ctx.fillRect(cx - 6, y - h + 12, 12, h - 24);
      ctx.strokeRect(cx - 6, y - h + 12, 12, h - 24);
      for (let k = -3; k <= 3; k += 3) { ctx.beginPath(); ctx.moveTo(cx + k, y - h + 14); ctx.lineTo(cx + k, y - 14); ctx.stroke(); }
    }
    for (let s = 0; s < 3; s++) { ctx.fillStyle = css(shade(color, 0.97 - s * 0.03)); ctx.fillRect(x - 6 - s * 6, y - 12 + s * 4, w + 12 + s * 12, 4); ctx.strokeRect(x - 6 - s * 6, y - 12 + s * 4, w + 12 + s * 12, 4); }
    if (label) text(label, x + w / 2, y - h + 6.5, `600 7px ${FONT.sans}`, ink(0.55), 'center', 'middle', 2.2);
  } else {
    ctx.fillStyle = color;
    if (kind === 'house') {
      ctx.beginPath(); ctx.moveTo(x, y); ctx.lineTo(x, y - h); ctx.lineTo(x + w / 2, y - h - w * 0.35); ctx.lineTo(x + w, y - h); ctx.lineTo(x + w, y); ctx.closePath(); ctx.fill(); shadowOff();
      ctx.strokeStyle = line; ctx.lineWidth = 0.9; ctx.stroke();
      ctx.fillStyle = css(shade(color, 0.9)); ctx.fillRect(x + w * 0.68, y - h - w * 0.3, 10, 18); ctx.strokeRect(x + w * 0.68, y - h - w * 0.3, 10, 18);
    } else {
      ctx.fillRect(x, y - h, w, h); shadowOff(); ctx.strokeStyle = line; ctx.lineWidth = 0.9; ctx.strokeRect(x, y - h, w, h);
      ctx.fillStyle = css(shade(color, 0.94)); ctx.fillRect(x - 3, y - h - 5, w + 6, 5); ctx.strokeRect(x - 3, y - h - 5, w + 6, 5);
    }
    if (windows) {
      const cols = Math.max(1, Math.floor((w - 16) / 22)), rows = Math.max(1, Math.floor((h - 24) / 30));
      for (let c = 0; c < cols; c++) for (let k = 0; k < rows; k++) {
        const wx = x + 12 + c * ((w - 24) / Math.max(1, cols - 1 || 1)) - (cols === 1 ? -(w - 24) / 2 + 5 : 5), wy = y - h + 14 + k * 30;
        ctx.fillStyle = r() < 0.3 ? 'rgba(201,150,58,0.35)' : css(shade(color, 0.85));
        ctx.fillRect(wx, wy, 10, 15); ctx.strokeStyle = line; ctx.strokeRect(wx, wy, 10, 15);
      }
    }
  }
  ctx.restore();
}
function pole(x, y, h, color = '#7A5A3A') {
  shadowOn(2, 2, 0.15); fillRR(x - 2.5, y - h, 5, h, 1, color); fillRR(x - 14, y - h + 8, 28, 4, 1, color); shadowOff();
  for (const dx of [-10, 0, 10]) circle(x + dx, y - h + 7, 2.2, '#DDE7E6', ink(0.4), 0.6);
}
// A sagging wire from a to b; returns a point function for s in [0, 1].
function wire(x1, y1, x2, y2, sag, o = {}) {
  const f = (s) => [lerp(x1, x2, s), lerp(y1, y2, s) + sag * 4 * s * (1 - s)];
  if (o.draw !== false) { ctx.save(); ctx.strokeStyle = o.color || ink(0.6); ctx.lineWidth = o.lw || 1.2; ctx.beginPath(); for (let i = 0; i <= 40; i++) { const [x, y] = f(i / 40); i ? ctx.lineTo(x, y) : ctx.moveTo(x, y); } ctx.stroke(); ctx.restore(); }
  return f;
}
function floor(y, x0 = 30, x1 = W - 30) {
  line(x0, y + 1, x1, y + 1, ink(0.38), 1);
  for (let x = x0 + 8; x < x1; x += 13) line(x, y + 2, x - 7, y + 9, ink(0.11), 0.8);
}
function lamp(x, y, h) {
  shadowOn(2, 2, 0.15);
  fillRR(x - 2, y - h, 4, h, 1, '#3A3A40'); fillRR(x - 7, y - 6, 14, 6, 1, '#3A3A40');
  ctx.beginPath(); ctx.moveTo(x - 8, y - h); ctx.lineTo(x + 8, y - h); ctx.lineTo(x + 5, y - h - 16); ctx.lineTo(x - 5, y - h - 16); ctx.closePath(); ctx.fillStyle = 'rgba(240,214,140,0.9)'; ctx.fill();
  shadowOff(); ctx.strokeStyle = '#3A3A40'; ctx.lineWidth = 1.2; ctx.stroke();
  fillRR(x - 7, y - h - 20, 14, 4, 1, '#3A3A40');
}
