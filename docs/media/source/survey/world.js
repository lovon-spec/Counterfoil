'use strict';
// The cross-section that most sheets share, drawn like a geological survey:
// a town of things people use, the standard locks under it, and the kind of
// ground each lock stands on. drawWorld(cam, state, t) draws it; state says
// what is shown, lit, cracked or fallen. World units: ground level is y = 0,
// up is negative, and one unit is one pixel at zoom 1.

const GROUND = 0, SOIL_B = 118, ROCK_B = 300, DEEP_B = 366;
const X_MIN = -700, X_BETS = 1520, X_RAV = 1630, X_MAX = 1910;
const PIER_TOP = 30;

// The bets, left to right. Each is one kind of ground.
const BLOCKS = [
  { id: 'old', name: 'OLD WORKINGS', sub: 'abandoned', x0: X_MIN, x1: 0, color: '#8E8A80', tex: 'rubble' },
  { id: 'fact', name: 'FACTORING', sub: 'un-multiplying two primes', x0: 0, x1: 200, color: '#8C6B4F', tex: 'masonry' },
  { id: 'curve', name: 'ELLIPTIC CURVES', short: 'CURVES', sub: 'and other discrete logarithms', x0: 200, x1: 500, color: '#3F5A88', tex: 'curves' },
  { id: 'latt', name: 'LATTICES', sub: 'short vectors in a vast grid', x0: 500, x1: 760, color: '#2C6B66', tex: 'lattice' },
  { id: 'code', name: 'CODES', sub: 'decoding a scrambled code', x0: 760, x1: 940, color: '#6F9478', tex: 'code' },
  { id: 'misc', name: 'NEWER GROUND', sub: 'isogenies · multivariate', x0: 940, x1: 1050, color: '#8E8A80', tex: 'rubble' },
  { id: 'hash', name: 'HASHES', sub: 'functions that only run forwards', x0: 1050, x1: 1330, color: '#C99A3B', tex: 'noise' },
  { id: 'ciph', name: 'CIPHERS', sub: 'scrambling that looks like noise', x0: 1330, x1: X_BETS, color: '#6E5E92', tex: 'weave' },
  { id: 'proof', name: 'PROVEN GROUND', short: 'PROVEN', sub: 'information theory', x0: X_RAV, x1: X_MAX, color: '#2D7A55', tex: 'ashlar' },
];
const BLOCK = Object.fromEntries(BLOCKS.map((b) => [b.id, b]));

// The locks. job: 'key' agrees on a secret, 'sign' proves who you are,
// 'cipher' scrambles, 'hash' fingerprints.
const SCHEMES = [
  { id: 'rsa', name: 'RSA', year: '1977', block: 'fact', x: 100, job: 'both', w: 40 },
  { id: 'dh', name: 'DH', year: '1976', block: 'curve', x: 252, job: 'key' },
  { id: 'ecdh', name: 'X25519', year: '2006', block: 'curve', x: 348, job: 'key' },
  { id: 'ecdsa', name: 'ECDSA', year: '1992', block: 'curve', x: 444, job: 'sign' },
  { id: 'mlkem', name: 'ML-KEM', year: '2024', block: 'latt', x: 566, job: 'key' },
  { id: 'mldsa', name: 'ML-DSA', year: '2024', block: 'latt', x: 654, job: 'sign' },
  { id: 'hawk', name: 'HAWK', year: '2026', block: 'latt', x: 730, job: 'sign', dead: true },
  { id: 'hqc', name: 'HQC', year: 'draft', block: 'code', x: 808, job: 'key' },
  { id: 'mceliece', name: 'McELIECE', year: '1978', block: 'code', x: 892, job: 'key' },
  { id: 'sike', name: 'SIKE', year: '2022', block: 'misc', x: 962, job: 'key', dead: true },
  { id: 'rainbow', name: 'RAINBOW', year: '2022', block: 'misc', x: 1030, job: 'sign', dead: true },
  { id: 'sha2', name: 'SHA-2', year: '2001', block: 'hash', x: 1106, job: 'hash' },
  { id: 'sha3', name: 'SHA-3', year: '2015', block: 'hash', x: 1196, job: 'hash' },
  { id: 'slhdsa', name: 'SLH-DSA', year: '2024', block: 'hash', x: 1284, job: 'sign' },
  { id: 'aes', name: 'AES', year: '2001', block: 'ciph', x: 1384, job: 'cipher' },
  { id: 'chacha', name: 'CHACHA20', year: '2008', block: 'ciph', x: 1468, job: 'cipher' },
  { id: 'otp', name: 'ONE-TIME PAD', year: '1949', block: 'proof', x: 1684, job: 'cipher' },
  { id: 'wc', name: 'WEGMAN–CARTER', year: '1981', block: 'proof', x: 1772, job: 'sign', ly: 17 },
  { id: 'shamir', name: 'SHAMIR', year: '1979', block: 'proof', x: 1858, job: 'key' },
];
const SCHEME = Object.fromEntries(SCHEMES.map((s) => [s.id, s]));

// The town. deps lists the locks a building leans on; top is where its name
// goes (above the roof and anything flying from it). Names and subtitles are
// kept short enough to clear the neighbours when every subtitle is showing.
const APPS = [
  { id: 'mail', name: 'PRIVATE MAIL', sub: 'PGP', x: 52, top: 96, deps: ['rsa', 'ecdh', 'aes', 'sha2'] },
  { id: 'bank', name: 'BANK CARDS', sub: 'and passports', x: 166, top: 110, deps: ['rsa', 'ecdsa', 'aes'] },
  { id: 'updates', name: 'UPDATES', sub: 'signed software', x: 288, top: 128, deps: ['rsa', 'ecdsa', 'sha2'] },
  { id: 'wallets', name: 'COIN WALLETS', sub: 'Bitcoin · Ethereum', x: 404, top: 112, deps: ['ecdsa', 'sha2', 'sha3'] },
  { id: 'web', name: 'THE WEB', sub: 'https', x: 548, top: 142, deps: ['rsa', 'ecdh', 'ecdsa', 'mlkem', 'aes', 'sha2'] },
  { id: 'chat', name: 'MESSENGERS', sub: 'Signal · iMessage · WhatsApp', x: 688, top: 138, deps: ['ecdh', 'ecdsa', 'mlkem', 'aes', 'sha2'] },
  { id: 'site', name: 'BEING BUILT', sub: 'code-based standards', x: 850, top: 104, deps: [] },
  { id: 'pit', name: '', sub: '', x: 995, top: 40, deps: [] },
  { id: 'mining', name: 'BITCOIN MINING', sub: 'proof of work', x: 1150, top: 118, deps: ['sha2'] },
  { id: 'disks', name: 'DISKS · PASSWORDS', sub: 'backups · SIM cards', x: 1424, top: 84, deps: ['aes', 'chacha', 'sha2'] },
  { id: 'house', name: 'COUNTERFOIL', sub: 'a clearing house', x: 1772, top: 140, deps: ['otp', 'wc', 'shamir'] },
];
const APP = Object.fromEntries(APPS.map((a) => [a.id, a]));

// ---------------------------------------------------------------- geometry
const rockTop = (x) => SOIL_B + 5 * Math.sin(x * 0.013 + 0.6) + 3 * Math.sin(x * 0.031 + 1.7);
const rockBot = (x) => ROCK_B + 4 * Math.sin(x * 0.017 + 2.1);
const FAULT = new Map();
BLOCKS.forEach((b, i) => { if (!FAULT.has(b.x0)) FAULT.set(b.x0, i % 2 ? 1 : -1); });
// Boundaries between blocks lean a little, as faults do; the ravine widens upward.
function faultX(xb, y) {
  if (xb === X_BETS) return xb + 0.1 * y + 2 * Math.sin(y * 0.09);
  if (xb === X_RAV) return xb - 0.1 * y + 2 * Math.sin(y * 0.08 + 2);
  if (xb === X_MIN || xb === X_MAX) return xb;
  return xb + 0.12 * (y - SOIL_B) * (FAULT.get(xb) || 1) + 2.5 * Math.sin(y * 0.07 + xb);
}
function tracePoly(pts, dx = 0, dy = 0) {
  ctx.beginPath(); ctx.moveTo(pts[0][0] + dx, pts[0][1] + dy);
  for (let i = 1; i < pts.length; i++) ctx.lineTo(pts[i][0] + dx, pts[i][1] + dy);
  ctx.closePath();
}
const CURVE_GLYPH = new Path2D();
(function () { // y^2 = x^3 - x: an oval and an open branch
  const f = (u) => Math.sqrt(Math.max(0, u * u * u - u)) * 7;
  for (let i = 0; i <= 16; i++) { const u = -1 + i / 16; i ? CURVE_GLYPH.lineTo(u * 7, f(u)) : CURVE_GLYPH.moveTo(u * 7, f(u)); }
  for (let i = 16; i >= 0; i--) { const u = -1 + i / 16; CURVE_GLYPH.lineTo(u * 7, -f(u)); }
  for (let i = 10; i >= 0; i--) { const u = 1 + (i / 10) * 0.72; i === 10 ? CURVE_GLYPH.moveTo(u * 7, -f(u)) : CURVE_GLYPH.lineTo(u * 7, -f(u)); }
  for (let i = 1; i <= 10; i++) { const u = 1 + (i / 10) * 0.72; CURVE_GLYPH.lineTo(u * 7, f(u)); }
})();

(function build() {
  for (const b of BLOCKS) {
    const pts = [], n = Math.max(6, Math.round((b.x1 - b.x0) / 14));
    for (let i = 0; i <= n; i++) { const x = lerp(b.x0, b.x1, i / n); pts.push([i === 0 ? faultX(b.x0, rockTop(x)) : i === n ? faultX(b.x1, rockTop(x)) : x, rockTop(x)]); }
    for (let i = 1; i <= 8; i++) { const y = lerp(rockTop(b.x1), rockBot(b.x1), i / 8); pts.push([faultX(b.x1, y), y]); }
    const xr = faultX(b.x1, rockBot(b.x1)), xl = faultX(b.x0, rockBot(b.x0));
    for (let i = n - 1; i >= 1; i--) { const x = lerp(xl, xr, i / n); pts.push([x, rockBot(lerp(b.x0, b.x1, i / n))]); }
    for (let i = 8; i >= 1; i--) { const y = lerp(rockTop(b.x0), rockBot(b.x0), i / 8); pts.push([faultX(b.x0, y), y]); }
    b.poly = pts; b.cx = (b.x0 + b.x1) / 2;
    b.tint = mix(b.color, C.paper, b.id === 'proof' ? 0.7 : 0.64);
    // texture
    const r = rng(hashCode(b.id)), x0 = b.x0 - 26, x1 = b.x1 + 26, y0 = SOIL_B - 12, y1 = ROCK_B + 8;
    if (b.tex === 'masonry') { // courses of uneven stones: a number laid out as a rectangle
      b.rects = [];
      for (let y = y0; y < y1;) { const h = 13 + r() * 7; for (let x = x0 - r() * 30; x < x1;) { const w = 18 + r() * 36; b.rects.push([x, y, w, h]); x += w; } y += h; }
    } else if (b.tex === 'curves') {
      b.glyphs = [];
      for (let gx = x0 + 24; gx < x1; gx += 44) for (let gy = y0 + 24; gy < y1; gy += 38) b.glyphs.push([gx + (r() - 0.5) * 18, gy + (r() - 0.5) * 14, 0.8 + r() * 0.55, (r() - 0.5) * 1.3, r() < 0.5 ? 1 : -1]);
    } else if (b.tex === 'lattice') { // a skewed grid of points
      b.dots = [];
      for (let i = -12; i < 40; i++) for (let j = -4; j < 20; j++) { const x = x0 + i * 13.5 + j * 4.5, y = y0 + i * 2.6 + j * 12.5; if (x > x0 && x < x1 && y > y0 && y < y1) b.dots.push([x, y]); }
    } else if (b.tex === 'code') { // rows of bits
      b.bits = [];
      for (let y = y0 + 4; y < y1; y += 9.5) for (let x = x0 + 3; x < x1; x += 7.5) if (r() < 0.46) b.bits.push([x, y]);
    } else if (b.tex === 'noise') {
      b.dots = [];
      const m = Math.round(((x1 - x0) * (y1 - y0)) / 46);
      for (let i = 0; i < m; i++) b.dots.push([lerp(x0, x1, r()), lerp(y0, y1, r()), 0.5 + r() * 0.9]);
    } else if (b.tex === 'ashlar') {
      b.rects = [];
      let row = 0;
      for (let y = y0; y < y1; y += 19, row++) for (let x = x0 - (row % 2 ? 23 : 0); x < x1; x += 46) b.rects.push([x, y, 46, 19]);
    } else if (b.tex === 'rubble') {
      b.shards = [];
      const m = Math.round(((x1 - x0) * (y1 - y0)) / 260);
      for (let i = 0; i < m; i++) { const cx = lerp(x0, x1, r()), cy = lerp(y0, y1, r()), s = 4 + r() * 7, a = r() * TAU; b.shards.push([0, 1, 2].map((k) => [cx + Math.cos(a + k * 2.1 + r() * 0.6) * s, cy + Math.sin(a + k * 2.1 + r() * 0.6) * s])); }
    }
    // cracks, from the depths upward and from the surface down
    b.cracks = [];
    const nc = Math.max(3, Math.round((b.x1 - b.x0) / 62));
    for (let i = 0; i < nc; i++) {
      const cx = lerp(b.x0 + 26, b.x1 - 26, (i + 0.5) / nc) + (r() - 0.5) * 24;
      b.cracks.push(i % 3 === 2
        ? crackLine(hashCode(b.id) + i * 17, cx, rockTop(cx) + 1, 96 + r() * 50, Math.PI / 2 + (r() - 0.5) * 0.5, { step: 10 })
        : crackLine(hashCode(b.id) + i * 17, cx, rockBot(cx) - 1, 120 + r() * 56, -Math.PI / 2 + (r() - 0.5) * 0.5, { step: 10 }));
    }
  }
  // pebbles in the soil, tufts on the ground
  const r = rng(77);
  build.pebbles = Array.from({ length: 300 }, () => [lerp(X_MIN, X_MAX, r()), 34 + r() * 76, 0.6 + r() * 1.3]);
  build.tufts = Array.from({ length: 90 }, () => [lerp(X_MIN, X_MAX, r()), 2 + r() * 3]);
  build.marks = Array.from({ length: 34 }, () => [lerp(X_MIN + 30, X_BETS - 20, r()), ROCK_B + 20 + r() * 34, r()]);
  window.WORLD_DECOR = { pebbles: build.pebbles, tufts: build.tufts, marks: build.marks };
})();
const DECOR = window.WORLD_DECOR;

// ------------------------------------------------------------------ state
// Everything a sheet can say about the world. Missing entries mean "as usual".
function worldState() {
  return {
    town: 1, links: 1, piers: 1, labels: 1, blockLabels: 1, pierLabels: 1, appLabels: 1, deepLabel: 1, sky: 1,
    rows: null, rowGap: 15, // building names: null = by zoom, 1 = always on the three rows; gap between rows in pixels
    cut: null,          // world y below which the ground is still closed (null = open)
    block: {},          // id -> { crack, fall, hi, dim }
    scheme: {},         // id -> { show, broken, hi, dim, watch }
    app: {},            // id -> { show, hit, warn, hi, dim, named }
    link: {},           // 'app>scheme' -> { k, broken }
    reveal: null,       // { house: 0..1 } how much of the clearing house's name shows
    extras: null, front: null,
  };
}
const bS = (st, id) => st.block[id] || {};
const sS = (st, id) => st.scheme[id] || {};
const aS = (st, id) => st.app[id] || {};

// -------------------------------------------------------------------- rock
function rockTexture(b, a) {
  const c = ink(0.2 * a), lw = px(0.7);
  ctx.strokeStyle = c; ctx.fillStyle = c; ctx.lineWidth = lw;
  if (b.tex === 'masonry' || b.tex === 'ashlar') {
    ctx.beginPath(); for (const [x, y, w, h] of b.rects) ctx.rect(x, y, w, h); ctx.stroke();
    if (b.tex === 'ashlar') { ctx.strokeStyle = ink(0.07 * a); ctx.beginPath(); for (const [x, y, w, h] of b.rects) for (let k = 4; k < h; k += 4) { ctx.moveTo(x + 3, y + k); ctx.lineTo(x + w - 3, y + k); } ctx.stroke(); }
  } else if (b.tex === 'curves') {
    for (const [x, y, s, rot, flip] of b.glyphs) { ctx.save(); ctx.translate(x, y); ctx.rotate(rot); ctx.scale(s * flip, s); ctx.lineWidth = lw / s; ctx.stroke(CURVE_GLYPH); ctx.restore(); }
  } else if (b.tex === 'lattice') {
    ctx.beginPath(); for (const [x, y] of b.dots) { ctx.moveTo(x + 1.15, y); ctx.arc(x, y, 1.15, 0, TAU); } ctx.fill();
  } else if (b.tex === 'code') {
    ctx.beginPath(); for (const [x, y] of b.bits) ctx.rect(x, y, 3.6, 3.6); ctx.fill();
  } else if (b.tex === 'noise') {
    ctx.beginPath(); for (const [x, y, s] of b.dots) { ctx.moveTo(x + s, y); ctx.arc(x, y, s, 0, TAU); } ctx.fill();
  } else if (b.tex === 'weave') {
    ctx.beginPath();
    const s = 11, x0 = b.x0 - 26, y0 = SOIL_B - 12;
    for (let i = 0; x0 + i * s < b.x1 + 26; i++) for (let j = 0; y0 + j * s < ROCK_B + 8; j++) {
      const x = x0 + i * s, y = y0 + j * s;
      if ((i + j) % 2) { ctx.moveTo(x + 1.5, y + 3.5); ctx.lineTo(x + s - 1.5, y + 3.5); ctx.moveTo(x + 1.5, y + 7.5); ctx.lineTo(x + s - 1.5, y + 7.5); }
      else { ctx.moveTo(x + 3.5, y + 1.5); ctx.lineTo(x + 3.5, y + s - 1.5); ctx.moveTo(x + 7.5, y + 1.5); ctx.lineTo(x + 7.5, y + s - 1.5); }
    }
    ctx.stroke();
  } else if (b.tex === 'rubble') {
    ctx.beginPath(); for (const p of b.shards) { ctx.moveTo(p[0][0], p[0][1]); ctx.lineTo(p[1][0], p[1][1]); ctx.lineTo(p[2][0], p[2][1]); ctx.closePath(); } ctx.stroke();
    ctx.strokeStyle = ink(0.07 * a); ctx.beginPath();
    for (let k = -400; k < b.x1 - b.x0 + 60; k += 9) { ctx.moveTo(b.x0 - 30 + k, ROCK_B + 10); ctx.lineTo(b.x0 - 30 + k + 200, SOIL_B - 14); } ctx.stroke();
  }
}
function drawBlock(b, st) {
  const s = bS(st, b.id), fall = s.fall || 0, crack = Math.max(s.crack || 0, fall), drop = 9 * eio(fall), dim = s.dim || 0;
  const dead = b.tex === 'rubble';
  let tint = b.tint;
  if (fall > 0) tint = mix(tint, mix(C.vermilion, C.paper, 0.62), 0.6 * fall);
  if (dim > 0) tint = mix(tint, C.paper, 0.62 * dim);
  ctx.save();
  tracePoly(b.poly, 0, drop); ctx.fillStyle = css(tint); ctx.fill();
  ctx.save(); ctx.clip(); ctx.translate(0, drop);
  rockTexture(b, (1 - 0.55 * dim) * (1 - 0.35 * fall));
  if (dead) { ctx.fillStyle = ink(0.06); ctx.fillRect(b.x0 - 30, SOIL_B - 14, b.x1 - b.x0 + 60, ROCK_B - SOIL_B + 30); }
  if (crack > 0) {
    b.cracks.forEach((c, i) => {
      const k = i < 2 ? crack : fall;   // a hairline uses two cracks; a fall opens them all
      drawCrack(c, clamp(k * 1.15 - i * 0.05), fall > 0.2 ? css(mix(C.ink, C.vermilion, 0.35 * fall), 0.92) : 'rgba(29,39,56,0.88)', px(lerp(1.5, 2.2, fall)));
    });
  }
  ctx.restore();
  tracePoly(b.poly, 0, drop); ctx.strokeStyle = ink(0.55 * (1 - 0.5 * dim)); ctx.lineWidth = px(1); ctx.lineJoin = 'round'; ctx.stroke();
  if ((s.hi || 0) > 0) { tracePoly(b.poly, 0, drop); ctx.strokeStyle = css(C.gold, s.hi); ctx.lineWidth = px(2.8); ctx.stroke(); }
  ctx.restore();
}
function drawDeep(st) {
  // Under the bets: nobody has dug to the bottom. No proof that any of these puzzles is hard.
  const xr = faultX(X_BETS, ROCK_B);
  ctx.save();
  ctx.beginPath(); ctx.moveTo(X_MIN, ROCK_B - 6);
  ctx.lineTo(xr + 3, ROCK_B - 6); ctx.lineTo(faultX(X_BETS, DEEP_B) + 2, DEEP_B); ctx.lineTo(X_MIN, DEEP_B); ctx.closePath();
  const g = ctx.createLinearGradient(0, ROCK_B, 0, DEEP_B);
  g.addColorStop(0, css(mix(C.paper2, C.ink, 0.1))); g.addColorStop(1, css(C.paper));
  ctx.fillStyle = g; ctx.fill(); ctx.clip();
  ctx.strokeStyle = ink(0.16); ctx.lineWidth = px(0.7);
  for (let j = 0; j < 7; j++) {   // hatching that thins out with depth
    const y = ROCK_B + 10 + j * 8.5; ctx.setLineDash([px(lerp(14, 3, j / 6)), px(lerp(3, 12, j / 6))]);
    ctx.beginPath(); ctx.moveTo(X_MIN, y); ctx.lineTo(xr + 40, y); ctx.stroke();
  }
  ctx.setLineDash([]);
  const qa = lod(0.36, 0.5);
  if (qa > 0) for (const [x, y, k] of DECOR.marks) text('?', x, y, `italic ${fs(13, 9, 16)}px ${FONT.serif}`, ink(0.3 * qa * (0.5 + k * 0.5)), 'center');
  ctx.restore();
  // Under the proven ground: a footing.
  const pl = faultX(X_RAV, ROCK_B), pb = faultX(X_RAV, DEEP_B);
  ctx.beginPath(); ctx.moveTo(pl - 2, ROCK_B - 5); ctx.lineTo(X_MAX, ROCK_B - 5); ctx.lineTo(X_MAX, DEEP_B); ctx.lineTo(pb - 8, DEEP_B); ctx.closePath();
  ctx.fillStyle = css(mix(C.green, C.paper, 0.45)); ctx.fill(); ctx.strokeStyle = ink(0.55); ctx.lineWidth = px(1); ctx.stroke();
  ctx.save(); ctx.clip(); ctx.strokeStyle = ink(0.16); ctx.lineWidth = px(0.7); ctx.beginPath();
  for (let k = -80; k < X_MAX - X_RAV + 80; k += 7) { ctx.moveTo(pl - 20 + k, DEEP_B + 2); ctx.lineTo(pl - 20 + k + 66, ROCK_B - 6); }
  ctx.stroke(); ctx.restore();
}
function drawRavine() {
  // the gap between the bets and the proven ground
  ctx.save();
  ctx.beginPath(); ctx.moveTo(faultX(X_BETS, 0), 0);
  for (let y = 0; y <= DEEP_B; y += 12) ctx.lineTo(faultX(X_BETS, y), y);
  ctx.lineTo(faultX(X_BETS, DEEP_B), DEEP_B); ctx.lineTo(faultX(X_RAV, DEEP_B), DEEP_B);
  for (let y = DEEP_B; y >= 0; y -= 12) ctx.lineTo(faultX(X_RAV, y), y);
  ctx.closePath();
  const g = ctx.createLinearGradient(0, 0, 0, DEEP_B);
  g.addColorStop(0, css(C.paper)); g.addColorStop(0.45, css(mix(C.paper2, C.ink, 0.14))); g.addColorStop(0.8, css(mix(C.paper2, C.ink, 0.3))); g.addColorStop(1, css(C.paper));
  ctx.fillStyle = g; ctx.fill(); ctx.clip();
  ctx.strokeStyle = ink(0.2); ctx.lineWidth = px(0.7); ctx.beginPath();
  for (let y = 26; y < ROCK_B + 20; y += lerp(11, 4, clamp(y / ROCK_B))) { ctx.moveTo(X_BETS - 10, y); ctx.lineTo(X_RAV + 10, y); }
  ctx.stroke();
  ctx.restore();
}
function drawSoil() {
  const seg2 = (xa, xb, wallA, wallB) => {
    ctx.beginPath(); ctx.moveTo(wallA ? faultX(xa, 0) : xa, 0);
    ctx.lineTo(wallB ? faultX(xb, 0) : xb, 0);
    if (wallB) for (let y = 0; y <= rockTop(xb); y += 10) ctx.lineTo(faultX(xb, y), y);
    for (let x = xb; x >= xa; x -= 14) ctx.lineTo(x === xb && wallB ? faultX(xb, rockTop(xb)) : x, rockTop(x) + 1);
    if (wallA) for (let y = rockTop(xa); y >= 0; y -= 10) ctx.lineTo(faultX(xa, y), y); else ctx.lineTo(xa, rockTop(xa));
    ctx.closePath(); ctx.fillStyle = C.paper2; ctx.fill();
  };
  seg2(X_MIN, X_BETS, false, true); seg2(X_RAV, X_MAX, true, false);
  ctx.fillStyle = ink(0.16);
  ctx.beginPath();
  for (const [x, y, s] of DECOR.pebbles) { if (x > X_BETS - 4 && x < X_RAV + 4) continue; if (y > rockTop(x) - 4) continue; ctx.moveTo(x + s, y); ctx.ellipse(x, y, s * 1.5, s, 0, 0, TAU); }
  ctx.fill();
}
function drawGround(st) {
  const xa = faultX(X_BETS, 0), xb = faultX(X_RAV, 0);
  line(X_MIN, 0, xa, 0, ink(0.6), px(1.3)); line(xb, 0, X_MAX, 0, ink(0.6), px(1.3));
  ctx.strokeStyle = ink(0.3); ctx.lineWidth = px(0.8); ctx.beginPath();
  for (const [x, h] of DECOR.tufts) { if (x > xa - 6 && x < xb + 6) continue; ctx.moveTo(x - 2, 0); ctx.lineTo(x - 3, -h); ctx.moveTo(x, 0); ctx.lineTo(x, -h - 1); ctx.moveTo(x + 2, 0); ctx.lineTo(x + 3.4, -h); }
  ctx.stroke();
  // a rope bridge across the gap
  const sag = (u) => 9 * 4 * u * (1 - u);
  ctx.strokeStyle = '#7A5A3A'; ctx.lineWidth = px(1.2);
  for (const lift of [0, -15]) { ctx.beginPath(); for (let i = 0; i <= 20; i++) { const u = i / 20, x = lerp(xa, xb, u), y = lift + sag(u) * (lift ? 0.8 : 1); i ? ctx.lineTo(x, y) : ctx.moveTo(x, y); } ctx.stroke(); }
  ctx.lineWidth = px(0.8); ctx.beginPath();
  for (let i = 1; i < 14; i++) { const u = i / 14, x = lerp(xa, xb, u); ctx.moveTo(x, sag(u)); ctx.lineTo(x, -15 + sag(u) * 0.8); }
  ctx.stroke();
  for (const x of [xa - 3, xb + 3]) fillRR(x - 2, -20, 4, 22, 1, '#7A5A3A');
}

// ------------------------------------------------------------------- links
// A building reaches its locks through conduits under the pavement: down,
// along a lane kept for each kind of ground, and down again to the pier.
const LANE = { fact: 5.5, curve: 9, latt: 12.5, code: 16, misc: 16, hash: 19.5, ciph: 23, proof: 12.5 };
function linkPts(a, i, s) {
  const n = a.deps.length, ax = a.x + (i - (n - 1) / 2) * 7, ly = LANE[s.block];
  return [[ax, 0], [ax, ly], [s.x, ly], [s.x, PIER_TOP - 5]];
}
function polyK(pts, k) {   // the first fraction k of a polyline
  const L = []; let tot = 0;
  for (let i = 1; i < pts.length; i++) { const d = Math.hypot(pts[i][0] - pts[i - 1][0], pts[i][1] - pts[i - 1][1]); L.push(d); tot += d; }
  let left = tot * clamp(k);
  ctx.beginPath(); ctx.moveTo(pts[0][0], pts[0][1]);
  for (let i = 1; i < pts.length; i++) {
    if (left >= L[i - 1]) { ctx.lineTo(pts[i][0], pts[i][1]); left -= L[i - 1]; }
    else { const u = left / (L[i - 1] || 1); ctx.lineTo(lerp(pts[i - 1][0], pts[i][0], u), lerp(pts[i - 1][1], pts[i][1], u)); break; }
  }
}
function drawLinks(st, t) {
  if (st.links <= 0) return;
  ctx.save(); ctx.lineJoin = 'round'; ctx.lineCap = 'round';
  for (const pass of [0, 1]) for (const a of APPS) {
    const as = aS(st, a.id); if ((as.show ?? 1) <= 0) continue;
    a.deps.forEach((id, i) => {
      const s = SCHEME[id], b = BLOCK[s.block], ls = st.link[a.id + '>' + id] || {}, k = ls.k || 0, ss = sS(st, id);
      if ((ss.show ?? 1) <= 0.5 && !k) return;
      const pts = linkPts(a, i, s);
      if (pass === 0) {
        const fade = st.links * (1 - 0.7 * Math.max(as.dim || 0, bS(st, s.block).dim || 0)) * lod(0.4, 0.62);
        if (fade <= 0) return;
        polyK(pts, 1); ctx.strokeStyle = css(b.color, 0.34 * fade); ctx.lineWidth = px(1); ctx.stroke();
      } else if (k > 0) {
        const col = ls.broken ? C.vermilion : b.color;
        polyK(pts, k); ctx.strokeStyle = css(C.card, 0.9); ctx.lineWidth = px(4.2); ctx.stroke();
        polyK(pts, k); ctx.strokeStyle = css(col, 1); ctx.lineWidth = px(2.2);
        if (ls.broken) ctx.setLineDash([px(4), px(4)]); ctx.stroke(); ctx.setLineDash([]);
      }
    });
  }
  ctx.restore();
}

// ------------------------------------------------------------------- piers
function jobIcon(job, color, open) {
  if (job === 'key') keyIcon(1, 0, 0.62, color, -0.5);
  else if (job === 'sign') waxSeal(0, 0, 6.4, { color });
  else if (job === 'hash') whorl(0, -1.5, 1, color);
  else if (job === 'both') { keyIcon(-1, -2.5, 0.5, color, -0.5); waxSeal(3.5, 3.5, 3.6, { color }); }
  else tinyLock(0, 0, 0.95, color, open);
}
function drawPier(s, st) {
  const ss = sS(st, s.id), show = ss.show ?? 1;
  if (show <= 0 || st.piers <= 0) return;
  const b = BLOCK[s.block], bs = bS(st, s.block), fall = bs.fall || 0, broken = Math.max(ss.broken || 0, fall, s.dead ? 1 : 0);
  const foot = rockTop(s.x) + 3 + 9 * eio(fall), w = s.w || 32, full = foot - PIER_TOP, hgt = full * (s.dead ? 0.52 : 1) * eout(clamp(show));
  const dim = Math.max(ss.dim || 0, bs.dim || 0), lean = (hashCode(s.id) % 2 ? 1 : -1) * (s.dead ? 0.2 : 0.1) * eio(broken);
  const stone = mix(mix(b.color, C.paper, 0.46), C.paper, 0.6 * dim), edge = ink(0.5 * (1 - 0.5 * dim));
  ctx.save(); ctx.globalAlpha *= st.piers; ctx.translate(s.x, foot + 4 * eio(broken)); ctx.rotate(lean);
  shadowOn(2, 2, 0.12);
  fillRR(-w / 2, -hgt, w, hgt, 1, css(stone)); shadowOff();
  ctx.strokeStyle = edge; ctx.lineWidth = px(0.8); ctx.strokeRect(-w / 2, -hgt, w, hgt);
  ctx.strokeStyle = ink(0.13 * (1 - 0.5 * dim)); ctx.beginPath();
  for (let k = -w / 2 + 6; k < w / 2 - 2; k += 6.5) { ctx.moveTo(k, -hgt + 5); ctx.lineTo(k, -6); } ctx.stroke();
  if (!s.dead) fillRR(-w / 2 - 4, -hgt - 6, w + 8, 7, 2, css(shade(stone, 1.06)), edge, px(0.8));
  else { // a snapped top
    ctx.beginPath(); ctx.moveTo(-w / 2, -hgt); ctx.lineTo(-w / 4, -hgt - 6); ctx.lineTo(0, -hgt + 2); ctx.lineTo(w / 4, -hgt - 4); ctx.lineTo(w / 2, -hgt); ctx.closePath();
    ctx.fillStyle = css(stone); ctx.fill(); ctx.strokeStyle = edge; ctx.stroke();
  }
  fillRR(-w / 2 - 4, -7, w + 8, 7, 1, css(shade(stone, 0.94)), edge, px(0.8));
  // the medallion: what job this lock does
  if (hgt > 44) {
    const my = -hgt * (s.dead ? 0.5 : 0.62);
    ctx.save(); ctx.translate(0, my);
    shadowOn(1, 1.5, 0.16); circle(0, 0, 13.5, css(mix(C.card, C.paper, 0.4 * dim))); shadowOff();
    circle(0, 0, 13.5, null, edge, px(0.9)); circle(0, 0, 11, null, css(b.color, 0.55 * (1 - 0.5 * dim)), px(1.1));
    ctx.globalAlpha *= 1 - 0.55 * dim;
    jobIcon(s.job, css(mix(b.color, '#8E8A80', 0.5 * broken)), broken);
    ctx.restore();
    if ((ss.hi || 0) > 0) circle(0, my, 16.5, null, css(C.gold, ss.hi), px(2.6));
  }
  ctx.restore();
}
function pierMarks(s, st) {   // name, year, and the red cross on a broken lock
  const ss = sS(st, s.id), show = ss.show ?? 1; if (show < 0.6 || st.piers <= 0) return;
  const bs = bS(st, s.block), fall = bs.fall || 0, broken = Math.max(ss.broken || 0, fall);
  const foot = rockTop(s.x) + 3 + 9 * eio(fall), dim = Math.max(ss.dim || 0, bs.dim || 0);
  const a = st.labels * st.pierLabels * lod(0.52, 0.64) * (1 - 0.7 * dim) * seg(show, 0.6, 1);
  if (a > 0) {
    const f = `600 ${fs(9.5, 8.6, 15)}px ${FONT.sans}`, sp = px(0.9), w = textW(s.name, f, sp) + px(9), h = fs(9.5, 8.6, 15) * 1.5, y = foot - 18 + px(s.ly || 0);
    ctx.save(); ctx.globalAlpha *= a;
    fillRR(s.x - w / 2, y - h / 2, w, h, px(2), 'rgba(251,246,234,0.95)', ink(0.5), px(0.8));
    text(s.name, s.x + sp / 2, y + px(0.6), f, s.dead ? ink(0.55) : C.ink, 'center', 'middle', sp);
    if (s.dead) line(s.x - w / 2 + px(3), y, s.x + w / 2 - px(3), y, css(C.vermilion, 0.9), px(1.2));
    ctx.restore();
    const ya = a * lod(0.86, 1.02);
    if (ya > 0 && !s.dead) text(s.year, s.x + (s.w || 32) / 2 + 7, foot - 40, `italic ${fs(11, 9.5, 14)}px ${FONT.serif}`, ink(0.62 * ya), 'left');
  }
  if (broken > 0.5 && !s.dead) badge(s.x + 12, foot - (foot - PIER_TOP) * 0.62 - 12, px(0.62) * eback(seg(broken, 0.5, 1)), C.vermilion, 'cross');
  if ((ss.watch || 0) > 0) { // under a magnifier: watched, not broken
    const k = eback(clamp(ss.watch)), x = s.x + 13, y = foot - (foot - PIER_TOP) * 0.62 - 13;
    ctx.save(); ctx.translate(x, y); ctx.scale(px(0.62) * k, px(0.62) * k);
    circle(1, 2, 11.5, 'rgba(60,44,22,0.2)'); circle(0, 0, 11.5, '#B98A22'); circle(0, 0, 9, null, 'rgba(251,246,234,0.9)', 1.2);
    text('?', 0, 0.8, `700 15px ${FONT.serif}`, '#FBF6EA', 'center');
    ctx.restore();
  }
}

// -------------------------------------------------------------------- town
let TONE = 0;   // 0 alive, 1 condemned: drains the colour from what is drawn
const tc = (c, k = 1) => css(mix(c, '#ABA398', TONE * 0.7 * k));
const toHex = (a) => '#' + a.map((v) => Math.round(clamp(v, 0, 255)).toString(16).padStart(2, '0')).join('');
const tcx = (c) => toHex(mix(c, '#ABA398', TONE * 0.7));   // for engine helpers that want a hex colour
const WALL = ['#E6DBC3', '#E0D2B6', '#EADFC8', '#DCCFB2'];
const edgeC = () => ink(0.3);
function wallBox(x, w, h, color, y = 0) {
  shadowOn(3, 3, 0.1); ctx.fillStyle = tc(color); ctx.fillRect(x - w / 2, y - h, w, h); shadowOff();
  ctx.strokeStyle = edgeC(); ctx.lineWidth = px(0.9); ctx.strokeRect(x - w / 2, y - h, w, h);
}
function panes(x0, y0, cols, rows, dx, dy, o = {}) {
  const { w = 9, h = 13, seed = 3, lit = 0.34, color = '#CDBF9F' } = o, r = rng(seed);
  for (let c = 0; c < cols; c++) for (let k = 0; k < rows; k++) {
    const on = r() < lit && TONE < 0.45;
    ctx.fillStyle = on ? 'rgba(218,164,62,0.6)' : tc(color); ctx.fillRect(x0 + c * dx, y0 + k * dy, w, h);
    ctx.strokeStyle = edgeC(); ctx.lineWidth = px(0.7); ctx.strokeRect(x0 + c * dx, y0 + k * dy, w, h);
  }
}
function roofTri(x, w, y, rise, color, over = 5) {
  ctx.beginPath(); ctx.moveTo(x - w / 2 - over, y); ctx.lineTo(x, y - rise); ctx.lineTo(x + w / 2 + over, y); ctx.closePath();
  shadowOn(2, 2, 0.08); ctx.fillStyle = tc(color); ctx.fill(); shadowOff();
  ctx.strokeStyle = edgeC(); ctx.lineWidth = px(0.9); ctx.stroke();
}
function doorway(x, w, h, color = '#6B4F33') {
  ctx.beginPath(); ctx.moveTo(x - w / 2, 0); ctx.lineTo(x - w / 2, -h + w / 2); ctx.arc(x, -h + w / 2, w / 2, Math.PI, 0); ctx.lineTo(x + w / 2, 0); ctx.closePath();
  ctx.fillStyle = tc(color); ctx.fill(); ctx.strokeStyle = edgeC(); ctx.lineWidth = px(0.8); ctx.stroke();
}
function signDisc(x, y, r, draw, ring = C.brass) {
  shadowOn(1.5, 2, 0.16); circle(x, y, r, tc(C.card)); shadowOff();
  circle(x, y, r, null, ink(0.5), px(0.9)); circle(x, y, r - 2.2, null, tc(ring), px(1.3));
  ctx.save(); ctx.translate(x, y); draw(); ctx.restore();
}
function smoke(x, y, t, n = 4) {
  for (let i = 0; i < n; i++) {
    const u = ((t * 0.16 + i / n) % 1), r0 = 3 + u * 7;
    circle(x + 6 * Math.sin(u * 5 + i) + u * 12, y - u * 34, r0, `rgba(251,246,234,${0.85 * (1 - u)})`, ink(0.16 * (1 - u)), px(0.7));
  }
}
const ROOF = { brick: mix('#A6533F', '#F3ECDD', 0.5), navy: mix('#26344D', '#F3ECDD', 0.6), teal: mix('#2C6B66', '#F3ECDD', 0.58), plum: mix('#6E5E92', '#F3ECDD', 0.58), ochre: mix('#C99A3B', '#F3ECDD', 0.5) };

const TOWN = {
  mail(a, t) { // a post office
    wallBox(0, 84, 56, WALL[0]); roofTri(0, 84, -56, 30, ROOF.brick);
    panes(-32, -44, 2, 1, 50, 0, { seed: 4 }); doorway(0, 16, 30);
    fillRR(-12, -53, 24, 7, 1, tc(C.card), edgeC(), px(0.7));
    // an envelope on a hanging sign
    line(40, -50, 54, -50, '#3A3A40', px(1.4)); fillRR(44, -49, 18, 12, 1, tc(C.card), ink(0.5), px(0.8));
    ctx.strokeStyle = ink(0.5); ctx.lineWidth = px(0.8); ctx.beginPath(); ctx.moveTo(44, -49); ctx.lineTo(53, -42); ctx.lineTo(62, -49); ctx.stroke();
    fillRR(-58, -22, 9, 22, 2, tc('#B5472F'), ink(0.5), px(0.7)); fillRR(-57, -17, 7, 1.6, 0.5, 'rgba(29,39,56,0.7)');
  },
  bank(a, t) {
    building(-62, 0, 124, 78, { kind: 'bank', color: tcx('#E4D9C2'), label: 'BANK', seed: 7 });
  },
  updates(a, t) { // a works that ships software
    fillRR(22, -116, 11, 40, 1, tc('#B98F6E'), edgeC(), px(0.8)); if (TONE < 0.5) smoke(27, -120, t);
    wallBox(0, 84, 80, WALL[1]);
    ctx.beginPath(); ctx.moveTo(-42, -80); for (let k = 0; k < 3; k++) { ctx.lineTo(-42 + k * 28, -98); ctx.lineTo(-14 + k * 28, -80); } ctx.closePath();
    ctx.fillStyle = tc(ROOF.navy); ctx.fill(); ctx.strokeStyle = edgeC(); ctx.lineWidth = px(0.9); ctx.stroke();
    panes(-34, -70, 4, 1, 19, 0, { seed: 9, w: 10, h: 12 });
    doorway(-22, 18, 32);
    signDisc(16, -30, 15, () => gear(0, 0, 7.2, 8, TONE < 0.5 ? t * 0.8 : 0.4, tc(C.brass)));
  },
  wallets(a, t) { // a strongroom for coins
    wallBox(0, 92, 54, WALL[3]);
    fillRR(-50, -60, 100, 7, 1, tc('#D2C4A4'), edgeC(), px(0.8));
    for (const k of [-30, 30]) { fillRR(k - 9, -42, 18, 22, 1, tc('#CDBF9F'), edgeC(), px(0.7)); for (const u of [-4.5, 0, 4.5]) line(k + u, -41, k + u, -21, ink(0.5), px(1)); }
    doorway(0, 20, 34, '#5A4630');
    line(0, -60, 0, -74, '#3A3A40', px(1.6));
    signDisc(0, -84, 13, () => { circle(0, 0, 8.6, tc(C.gold), ink(0.5), px(0.7)); circle(0, 0, 6.2, null, 'rgba(255,255,255,0.5)', px(0.8)); line(-2.2, -4.2, -2.2, 4.2, 'rgba(29,39,56,0.7)', px(1.2)); line(1.6, -4.2, 1.6, 4.2, 'rgba(29,39,56,0.7)', px(1.2)); }, C.gold);
  },
  web(a, t) { // a market hall with a padlock over the door
    wallBox(0, 150, 86, WALL[2]);
    fillRR(-80, -92, 160, 7, 1, tc('#D8CBAC'), edgeC(), px(0.8));
    for (let k = 0; k < 5; k++) doorway(-56 + k * 28, 19, 36, '#70583D');
    panes(-62, -78, 6, 1, 22.4, 0, { seed: 12, w: 11, h: 15 });
    line(0, -92, 0, -100, '#3A3A40', px(1.6));
    signDisc(0, -113, 15, () => tinyLock(0, 1.5, 1.25, tc(C.brass)));
    line(62, -92, 62, -122, '#3A3A40', px(1.2));
    ctx.beginPath(); ctx.moveTo(62, -122); ctx.lineTo(80 + 2 * Math.sin(t * 2.2), -118); ctx.lineTo(62, -112); ctx.closePath(); ctx.fillStyle = tc(C.teal); ctx.fill();
  },
  chat(a, t) { // a tall house with a speech bubble for a sign
    wallBox(0, 62, 96, WALL[0]); roofTri(0, 62, -96, 26, ROOF.teal);
    panes(-21, -86, 2, 3, 30, 24, { seed: 15, w: 11, h: 14 }); doorway(0, 15, 26);
    line(31, -70, 46, -70, '#3A3A40', px(1.4));
    ctx.save(); ctx.translate(56, -72);
    shadowOn(1.5, 2, 0.16); fillRR(-13, -10, 26, 18, 6, tc(C.card)); shadowOff(); fillRR(-13, -10, 26, 18, 6, null, ink(0.5), px(0.9));
    ctx.beginPath(); ctx.moveTo(-6, 8); ctx.lineTo(-9, 14); ctx.lineTo(-1, 8); ctx.closePath(); ctx.fillStyle = tc(C.card); ctx.fill(); ctx.strokeStyle = ink(0.5); ctx.lineWidth = px(0.9); ctx.stroke();
    for (const k of [-6, 0, 6]) circle(k, -1, 1.7, tc(C.teal));
    ctx.restore();
  },
  site(a, t) { // scaffolding: the code-based standard is still being built
    const col = tc('#8B6B48');
    fillRR(-36, -34, 72, 34, 0, tc(WALL[1]), edgeC(), px(0.8));
    ctx.strokeStyle = ink(0.18); ctx.lineWidth = px(0.7); ctx.beginPath();
    for (let j = 0; j < 4; j++) { ctx.moveTo(-36, -8 - j * 8.5); ctx.lineTo(36, -8 - j * 8.5); for (let i = 0; i < 6; i++) { const x = -36 + i * 12 + (j % 2 ? 6 : 0); ctx.moveTo(x, -8 - j * 8.5); ctx.lineTo(x, -j * 8.5); } }
    ctx.stroke();
    ctx.strokeStyle = col; ctx.lineWidth = px(1.7); ctx.lineCap = 'round'; ctx.beginPath();
    for (const x of [-46, -15, 15, 46]) { ctx.moveTo(x, 0); ctx.lineTo(x, -86); }
    for (const y of [-28, -56, -84]) { ctx.moveTo(-50, y); ctx.lineTo(50, y); }
    ctx.stroke(); ctx.lineWidth = px(1); ctx.beginPath();
    ctx.moveTo(-46, -28); ctx.lineTo(-15, -56); ctx.moveTo(15, -28); ctx.lineTo(46, -56); ctx.moveTo(-15, -56); ctx.lineTo(15, -84); ctx.stroke();
    // a jib with a block swinging from it
    line(46, -86, 46, -100, col, px(1.7)); line(34, -100, 74, -100, col, px(1.7)); line(46, -100, 74, -100, col, px(1));
    const sw = 70 + 2.5 * Math.sin(t * 1.3); line(70, -100, sw, -66, ink(0.5), px(0.8)); fillRR(sw - 7, -66, 14, 9, 1, tc(mix('#6F9478', '#F3ECDD', 0.3)), ink(0.5), px(0.7));
  },
  pit(a, t) { // fenced off: ground that has given way
    ctx.strokeStyle = tc('#8B6B48'); ctx.lineWidth = px(1.5); ctx.lineCap = 'round'; ctx.beginPath();
    for (let x = -42; x <= 42; x += 14) { ctx.moveTo(x, 0); ctx.lineTo(x, -18); }
    ctx.moveTo(-44, -13); ctx.lineTo(44, -13); ctx.moveTo(-44, -6); ctx.lineTo(44, -6); ctx.stroke();
    ctx.beginPath(); ctx.moveTo(0, -40); ctx.lineTo(12, -20); ctx.lineTo(-12, -20); ctx.closePath(); ctx.fillStyle = tc('#E2B94E'); ctx.fill(); ctx.strokeStyle = ink(0.6); ctx.lineWidth = px(1); ctx.stroke();
    text('!', 0, -27, `700 11px ${FONT.sans}`, C.ink, 'center');
  },
  mining(a, t) { // a pithead over the shaft
    const col = tc('#6B5338');
    wallBox(-34, 40, 34, WALL[3]); roofTri(-34, 40, -34, 14, ROOF.ochre);
    panes(-46, -24, 2, 1, 16, 0, { seed: 21, w: 8, h: 10 });
    ctx.strokeStyle = col; ctx.lineWidth = px(2.2); ctx.lineCap = 'round'; ctx.beginPath();
    ctx.moveTo(-6, 0); ctx.lineTo(14, -92); ctx.moveTo(40, 0); ctx.lineTo(18, -92); ctx.moveTo(-18, -34); ctx.lineTo(13, -88);
    ctx.stroke(); ctx.lineWidth = px(1.1); ctx.beginPath();
    ctx.moveTo(1, -30); ctx.lineTo(33, -30); ctx.moveTo(7, -60); ctx.lineTo(26, -60); ctx.moveTo(1, -30); ctx.lineTo(26, -60); ctx.moveTo(33, -30); ctx.lineTo(7, -60); ctx.stroke();
    const wa = TONE < 0.5 ? t * 1.6 : 0.3;
    circle(16, -96, 11, null, col, px(2)); for (let k = 0; k < 4; k++) line(16 + Math.cos(wa + k * Math.PI / 4) * 10, -96 + Math.sin(wa + k * Math.PI / 4) * 10, 16 - Math.cos(wa + k * Math.PI / 4) * 10, -96 - Math.sin(wa + k * Math.PI / 4) * 10, col, px(0.9));
    circle(16, -96, 2, col);
    line(-18, -36, 6, -100, ink(0.45), px(0.8)); line(22, -86, 22, 0, ink(0.45), px(0.8));
  },
  disks(a, t) { // a vault
    wallBox(0, 118, 56, WALL[1]);
    fillRR(-63, -63, 126, 8, 1, tc('#D0C2A2'), edgeC(), px(0.8));
    for (const k of [-46, 46]) panes(k - 5, -46, 1, 1, 0, 0, { seed: 30 + k, w: 10, h: 8 });
    shadowOn(1.5, 2, 0.14); circle(0, -25, 20, tc('#9AA3A8')); shadowOff();
    circle(0, -25, 20, null, ink(0.55), px(1)); circle(0, -25, 15, null, ink(0.35), px(0.8));
    const wa = 0.4 + (TONE < 0.5 ? 0.15 * Math.sin(t * 0.7) : 0);
    for (let k = 0; k < 3; k++) line(Math.cos(wa + k * Math.PI / 3) * 11, -25 + Math.sin(wa + k * Math.PI / 3) * 11, -Math.cos(wa + k * Math.PI / 3) * 11, -25 - Math.sin(wa + k * Math.PI / 3) * 11, tc('#4A4F58'), px(1.8));
    circle(0, -25, 4, tc(C.brass), ink(0.5), px(0.7));
  },
  house(a, t, st) { // the clearing house on the proven ground
    building(-66, 0, 132, 76, { kind: 'bank', color: tcx('#E6DCC6'), label: (st.reveal && st.reveal.house > 0.5) ? 'CLEARING HOUSE' : '', seed: 41 });
    line(0, -76 - 26, 0, -76 - 52, '#3A3A40', px(1.3));
    ctx.beginPath(); ctx.moveTo(0, -128); ctx.lineTo(20 + 2 * Math.sin(t * 2), -123); ctx.lineTo(0, -117); ctx.closePath(); ctx.fillStyle = tc(C.green); ctx.fill();
  },
};
function drawApp(a, st, t) {
  const as = aS(st, a.id), show = (as.show ?? 1) * st.town;
  if (show <= 0) return;
  const hit = as.hit || 0, dim = as.dim || 0;
  ctx.save(); ctx.translate(a.x, GROUND + 4 * eio(hit));
  ctx.rotate(0.035 * eio(hit) * (hashCode(a.id) % 2 ? 1 : -1));
  const k = clamp(show); ctx.scale(1, k < 1 ? Math.max(0.001, eback(k)) : 1);
  ctx.globalAlpha *= clamp(show * 3) * (1 - 0.72 * dim);
  TONE = hit;
  try { TOWN[a.id](a, t, st); } finally { TONE = 0; }
  ctx.restore();
  if ((as.hi || 0) > 0) { ctx.save(); ctx.globalAlpha *= as.hi; line(a.x - 46, 3.5, a.x + 46, 3.5, C.gold, px(3)); ctx.restore(); }
}
function appMarks(a, st) {
  const as = aS(st, a.id), show = (as.show ?? 1) * st.town; if (show < 0.7 || !a.name) return;
  const hit = as.hit || 0, dim = as.dim || 0, named = a.id === 'house' ? (st.reveal ? st.reveal.house || 0 : 0) : 1;
  const al = st.labels * st.appLabels * (1 - 0.75 * dim) * seg(show, 0.7, 1) * named * lod(0.34, 0.42);
  // Close up a name sits over its own roof. Far out the names would collide,
  // so they move to three fixed rows, each with a leader down to its building.
  const far = st.rows ?? lod(0.8, 0.66), row = -(152 + (APPS.indexOf(a) % 3) * px(st.rowGap || 15)), y = lerp(-a.top - fs(9, 8), row, far);
  if (al > 0) {
    const f = `600 ${fs(10.5, 9.5, 17)}px ${FONT.sans}`, sp = px(1.3);
    if (far > 0 && y + fs(8, 7) < -a.top - 3) line(a.x, y + fs(8, 7), a.x, -a.top - 3, ink(0.3 * far * al), px(0.8));
    text(a.name, a.x + sp / 2, y, f, hit > 0.5 ? css(mix(C.ink, C.vermilion, 0.75), al) : ink(al), 'center', 'middle', sp);
    const sa = al * Math.max(as.sub || 0, lod(1.0, 1.12));
    if (sa > 0 && a.sub) text(a.sub, a.x, y + fs(13.5, 12, 21), `italic ${fs(11.5, 10.5, 18)}px ${FONT.serif}`, ink(0.68 * sa), 'center');
  }
  const bx = a.x + 30, by = -a.top + 6;
  if (hit > 0.35) badge(bx, by, px(0.78) * eback(seg(hit, 0.35, 0.9)), C.vermilion, 'cross');
  else if ((as.warn || 0) > 0) {
    ctx.save(); ctx.translate(bx, by); const k = px(0.78) * eback(clamp(as.warn)); ctx.scale(k, k);
    circle(1, 2, 11.5, 'rgba(60,44,22,0.2)'); circle(0, 0, 11.5, '#B98A22'); circle(0, 0, 9, null, 'rgba(251,246,234,0.9)', 1.2);
    text('!', 0, 0.6, `800 14px ${FONT.sans}`, '#FBF6EA', 'center');
    ctx.restore();
  }
}

// ------------------------------------------------------------- sky, labels
function drawSky(st, t) {
  if (st.sky <= 0) return;
  // far hills
  ctx.save(); ctx.globalAlpha *= st.sky;
  ctx.beginPath(); ctx.moveTo(X_MIN, 0);
  for (let x = X_MIN; x <= X_MAX; x += 20) ctx.lineTo(x, -34 - 22 * Math.sin(x * 0.0041 + 1) - 12 * Math.sin(x * 0.011 + 0.3));
  ctx.lineTo(X_MAX, 0); ctx.closePath(); ctx.fillStyle = css(mix(C.paper2, C.paper, 0.35)); ctx.fill();
  ctx.strokeStyle = ink(0.1); ctx.lineWidth = px(0.8); ctx.stroke();
  for (const [x0, y, s, v] of [[-300, -238, 1.1, 5], [260, -262, 0.8, 3.4], [760, -232, 1.25, 4.3], [1250, -268, 0.9, 3], [1700, -244, 1.05, 4.6]]) {
    const span = X_MAX - X_MIN + 300, x = X_MIN - 150 + ((((x0 - X_MIN + 150 + t * v) % span) + span) % span);
    cloud(x, y, s, 0.9);
  }
  for (const [x0, y, ph] of [[420, -206, 0], [446, -214, 1.3], [1010, -196, 2.2], [1032, -188, 0.6], [1052, -200, 3]]) bird(x0 + t * 6 + 3 * Math.sin(t + ph), y + 3 * Math.sin(t * 0.7 + ph), 1, t * 7 + ph);
  ctx.restore();
}
function blockMarks(b, st) {
  const s = bS(st, b.id), dim = s.dim || 0, fall = s.fall || 0;
  if (b.id === 'old' || st.labels * st.blockLabels <= 0) return;
  const narrow = b.x1 - b.x0 < 130, a = st.labels * st.blockLabels * (1 - 0.72 * dim) * (narrow ? lod(0.62, 0.78) : 1);
  if (a <= 0) return;
  const size = fs(11, 10.5, 22), f = `600 ${size}px ${FONT.sans}`, sp = px(1.6), fsub = `italic ${fs(12, 11, 21)}px ${FONT.serif}`;
  const name = CAMZ < 0.46 && b.short ? b.short : b.name;   // far out, the long names would run into each other
  // a narrow block gets its name only, set a little lower so that it clears its neighbours
  const subA = lod(0.6, 0.74) * (b.sub && !narrow ? 1 : 0), y = ROCK_B - 34 + 9 * eio(fall) - (subA > 0.5 ? size * 0.4 : 0) + (narrow ? px(24) : 0);
  const w = Math.max(textW(name, f, sp), subA > 0.5 ? textW(b.sub, fsub) : 0) + px(16), h = size * (subA > 0.5 ? 3 : 1.75);
  ctx.save(); ctx.globalAlpha *= a;
  shadowOn(1.5, 2, 0.14); fillRR(b.cx - w / 2, y - size * 0.9, w, h, px(2), C.card); shadowOff();
  fillRR(b.cx - w / 2, y - size * 0.9, w, h, px(2), null, ink(0.55), px(0.9));
  fillRR(b.cx - w / 2 + px(2.5), y - size * 0.9 + px(2.5), w - px(5), h - px(5), px(1), null, css(b.color, 0.7), px(0.9));
  text(name, b.cx + sp / 2, y + px(0.5), f, fall > 0.5 ? css(mix(C.ink, C.vermilion, 0.7)) : C.ink, 'center', 'middle', sp);
  if (subA > 0.5) text(b.sub, b.cx, y + size * 1.3, fsub, ink(0.72), 'center');
  ctx.restore();
}
function deepMarks(st) {
  const a = st.labels * st.deepLabel; if (a <= 0) return;
  const f = `600 ${fs(10.5, 10, 20)}px ${FONT.sans}`, sp = px(3), y = ROCK_B + 38;
  text('UNSURVEYED', 740 + sp / 2, y - fs(8, 7), f, ink(0.66 * a), 'center', 'middle', sp);
  const sa = a * lod(0.36, 0.45);
  if (sa > 0) text('no proof that any of these puzzles is hard', 740, y + fs(9, 8), `italic ${fs(12.5, 11.5, 22)}px ${FONT.serif}`, ink(0.7 * sa), 'center');
  text('PROOF', (X_RAV + X_MAX) / 2 + sp / 2, y - fs(8, 7), f, css(shade(C.green, 0.62), a), 'center', 'middle', sp);
  if (sa > 0) text('Shannon, 1949', (X_RAV + X_MAX) / 2, y + fs(9, 8), `italic ${fs(12.5, 11.5, 22)}px ${FONT.serif}`, ink(0.85 * sa), 'center');
}
// Ground that is still closed: paper over everything below st.cut.
function drawCurtain(cut) {
  if (cut == null || cut >= DEEP_B + 40) return;
  ctx.fillStyle = C.paper; ctx.fillRect(X_MIN - 400, cut, X_MAX - X_MIN + 800, DEEP_B + 400 - cut);
  if (cut > 1) {   // the edge of the cutaway, like the lip of a trench
    ctx.strokeStyle = ink(0.5); ctx.lineWidth = px(1); ctx.setLineDash([px(7), px(4)]);
    ctx.beginPath(); ctx.moveTo(X_MIN, cut); ctx.lineTo(faultX(X_BETS, cut), cut); ctx.moveTo(faultX(X_RAV, cut), cut); ctx.lineTo(X_MAX, cut); ctx.stroke(); ctx.setLineDash([]);
  }
}

// ------------------------------------------------------------------- world
function drawWorld(cam, st, t = 0) {
  inWorld(cam, () => {
    drawSky(st, t);
    drawDeep(st);
    drawRavine();
    for (const b of BLOCKS) drawBlock(b, st);
    drawSoil();
    drawLinks(st, t);
    for (const s of SCHEMES) drawPier(s, st);
    drawCurtain(st.cut);
    drawGround(st);
    for (const a of APPS) drawApp(a, st, t);
    if (st.extras) st.extras();
    if (st.labels > 0) {
      if (st.cut == null || st.cut > ROCK_B - 20) for (const b of BLOCKS) blockMarks(b, st);
      if (st.cut == null || st.cut > DEEP_B) deepMarks(st);
      if (st.cut == null || st.cut > SOIL_B - 10) for (const s of SCHEMES) pierMarks(s, st);
      for (const a of APPS) appMarks(a, st);
    }
    if (st.front) st.front();
  });
}
// ---------------------------------------------------------- state helpers
// Light the conduits from a building to its locks (all of them, or `only`).
function lightLinks(st, appId, k, only) {
  for (const id of APP[appId].deps) if (!only || only.includes(id)) st.link[appId + '>' + id] = { ...(st.link[appId + '>' + id] || {}), k };
}
// Fade every kind of ground except `ids`, with the locks standing on it.
function focusBlocks(st, ids, k) {
  if (k <= 0) return;
  for (const b of BLOCKS) if (!ids.includes(b.id)) st.block[b.id] = { ...bS(st, b.id), dim: Math.max(bS(st, b.id).dim || 0, k) };
}
// Fade every building except `ids`.
function focusApps(st, ids, k) {
  if (k <= 0) return;
  for (const a of APPS) if (!ids.includes(a.id)) st.app[a.id] = { ...aS(st, a.id), dim: Math.max(aS(st, a.id).dim || 0, k) };
}
// A kind of ground gives way: it cracks and sinks, and its locks go with it.
function fellBlock(st, id, k) { if (k > 0) st.block[id] = { ...bS(st, id), fall: k }; }
function hitApps(st, ids, k) { if (k > 0) for (const id of ids) st.app[id] = { ...aS(st, id), hit: k }; }
function warnApps(st, ids, k) { if (k > 0) for (const id of ids) st.app[id] = { ...aS(st, id), warn: k }; }

// Camera presets: the whole strip, and the bets without the old workings.
const VIEW = {
  all: { x: 935, y: 62, z: 0.474 },
  bets: { x: 760, y: 62, z: 0.6 },
  column: (x, z = 0.72) => ({ x, y: 66, z }),
};
