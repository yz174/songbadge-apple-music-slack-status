const $ = (s) => document.querySelector(s);
const canvas = $('#light');
const gl = canvas.getContext('webgl2', { premultipliedAlpha: true, alpha: true, antialias: false });
const still = matchMedia('(prefers-reduced-motion: reduce)').matches;
const clamp = (x, a = 0, b = 1) => Math.min(b, Math.max(a, x));
const ease = (x) => { x = clamp(x); return x * x * (3 - 2 * x); };
const between = (t, a, b) => ease((t - a) / (b - a));
const post = (word) => window.webkit?.messageHandlers?.welcome?.postMessage(word);

const compile = (type, text) => {
  const s = gl.createShader(type);
  gl.shaderSource(s, text);
  gl.compileShader(s);
  if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw Error(gl.getShaderInfoLog(s));
  return s;
};
const program = gl.createProgram();
gl.attachShader(program, compile(gl.VERTEX_SHADER, '#version 300 es\nvoid main(){vec2 p=vec2((gl_VertexID<<1)&2,gl_VertexID&2);gl_Position=vec4(p*2.-1.,0.,1.);}'));
gl.attachShader(program, compile(gl.FRAGMENT_SHADER, glsl));
gl.linkProgram(program);
if (!gl.getProgramParameter(program, gl.LINK_STATUS)) throw Error(gl.getProgramInfoLog(program));
gl.useProgram(program);
const at = {};
for (let i = 0; i < gl.getProgramParameter(program, gl.ACTIVE_UNIFORMS); i++) {
  const { name } = gl.getActiveUniform(program, i);
  at[name] = gl.getUniformLocation(program, name);
}
const send = (u) => {
  for (const [k, v] of Object.entries(u)) {
    if (Array.isArray(v)) gl.uniform2f(at[k], v[0], v[1]);
    else gl.uniform1f(at[k], v);
  }
};
const texture = (unit, image) => {
  gl.activeTexture(gl.TEXTURE0 + unit);
  gl.bindTexture(gl.TEXTURE_2D, gl.createTexture());
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, gl.RGBA, gl.UNSIGNED_BYTE, image);
  gl.generateMipmap(gl.TEXTURE_2D);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR_MIPMAP_LINEAR);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
};
function noteImage() {
  const c = document.createElement('canvas');
  c.width = c.height = 1024;
  const g = c.getContext('2d');
  const k = 512 / 332;
  g.setTransform(k, 0, 0, k, 512 - 540 * k, 512 - 540 * k);
  g.fillStyle = g.strokeStyle = '#fff';
  g.lineJoin = 'round';
  g.lineWidth = 14;
  const p = new Path2D('M444 374L704 284V650H684V412L464 487V730H444Z');
  g.fill(p);
  g.stroke(p);
  for (const [x, y] of [[390, 729], [632, 652]]) {
    g.beginPath();
    g.ellipse(x, y, 82, 64, -0.42, 0, 7);
    g.fill();
  }
  return c;
}
texture(0, noteImage());
texture(1, new ImageData(1, 1));
gl.uniform1i(at.note, 0);
gl.uniform1i(at.cover, 1);

const spring = (x, k, c) => ({ x, v: 0, to: x, k, c });
const move = (s, dt) => { s.v += ((s.to - s.x) * s.k - s.v * s.c) * dt; s.x += s.v * dt; };
const keys = (K) => (t) => {
  const n = K.length;
  if (t <= K[0][0]) return K[0][1];
  if (t >= K[n - 1][0]) return K[n - 1][1];
  let i = 0;
  while (t > K[i + 1][0]) i++;
  const sl = (j) => (K[j + 1][1] - K[j][1]) / (K[j + 1][0] - K[j][0]);
  const tan = (j) => { if (j <= 0 || j >= n - 1) return 0; const a = sl(j - 1), b = sl(j); return a * b <= 0 ? 0 : (2 * a * b) / (a + b); };
  const h = K[i + 1][0] - K[i][0], u = (t - K[i][0]) / h, u2 = u * u, u3 = u2 * u;
  return K[i][1] * (2 * u3 - 3 * u2 + 1) + h * tan(i) * (u3 - 2 * u2 + u) + K[i + 1][1] * (3 * u2 - 2 * u3) + h * tan(i + 1) * (u3 - u2);
};
const born = {
  size: keys([[0, 0.02], [0.1, 0.34], [0.5, 0.5], [0.8, 0.56], [0.98, 0.86], [1.14, 1.05], [1.36, 0.985], [1.6, 1]]),
  rnd: keys([[0, 1], [0.78, 1], [0.94, 0.4], [1.1, 0.06], [1.28, 0]]),
  nS: keys([[0, 1.15], [0.3, 1.34], [0.8, 1.36], [1, 1.2], [1.3, 1.03], [1.6, 1]]),
  D0: keys([[0, 0.3], [0.5, 0.42], [0.95, 0.56], [1.2, 0.54], [1.7, 0.47]]),
  light: keys([[0, 0], [0.25, 0.35], [0.8, 0.4], [1.0, 1], [2, 1]]),
  gain: keys([[0, 0], [0.3, 0.1], [0.84, 0.12], [1.12, 2.4], [1.5, 1.5], [2.4, 1.05]]),
  reach: keys([[0, 0.6], [0.95, 0.7], [1.5, 9], [2, 14]]),
  sweep: keys([[0, -0.9], [0.95, -0.8], [2.6, 0]]),
};
const stages = {
  hello: { dim: 0.8 },
  choose: { dim: 0.8, gain: 0.5, size: 0.86 },
  asking: { dim: 0.8, gain: 0.3, size: 0.5, lift: 1 },
  finding: { dim: 0.8, gain: 0.5, size: 0.86, lift: 0 },
  song: { dim: 0.84, gain: 1.15, size: 1.1 },
  land: {},
};
const s = { stage: 'loading', t: 0, clock: 0 };
const m = { dim: spring(0, 60, 15), rx: spring(0, 46, 9), ry: spring(0, 46, 9), gain: spring(1.05, 40, 12), flip: spring(0, 34, 8.6), size: spring(1, 80, 15), lift: spring(0, 60, 14) };
let pointer = [0, 0], P2 = [0, 0], want = null;

function frame(dt) {
  s.t += dt;
  s.clock += dt;
  if (want) {
    want.focus({ preventScroll: true });
    if (document.activeElement === want) want = null;
  }
  if (still) {
    m.dim.x += (m.dim.to - m.dim.x) * Math.min(1, dt * 15);
    if (s.t >= 0.1) for (const k of ['gain', 'flip', 'size', 'lift']) m[k].x = m[k].to;
  } else for (const x of Object.values(m)) move(x, dt);
  const w = canvas.clientWidth, h = canvas.clientHeight;
  const S0 = clamp(Math.min(w, h) * 0.155, 66, 150);
  const C = [w / 2, h * (0.4 - 0.24 * m.lift.x)];
  const P1 = [C[0] + (P2[0] - C[0]) * 0.18, Math.max(C[1] - h * 0.62, -h * 0.16)];
  const u = {
    res: [canvas.width, canvas.height], dpr: canvas.width / w, C, S: S0 * m.size.x, tilt: [m.rx.x, m.ry.x + m.flip.x * Math.PI], src: [0, 0], P1, P2,
    reach: 14, now: s.clock, rnd: 0, nS: 1, D0: 0.47, wav: 0, wavT: 0, light: 1, gain: m.gain.x, dim: m.dim.x, show: 0, fly: 0, ringT: 0, beat: 0,
  };
  if (s.stage !== 'loading' && s.stage !== 'land') {
    u.show = 1;
    if (!still) {
      m.rx.to = -pointer[1] * 0.34 + Math.sin(s.clock * 0.7) * 0.05;
      m.ry.to = pointer[0] * 0.5 + Math.cos(s.clock * 0.55) * 0.09;
    }
    u.src = [-m.ry.x * 0.95, m.rx.x * 0.95];
  }
  if (s.stage === 'hello') {
    const t = still ? 9 : s.t;
    u.S *= born.size(t);
    for (const k of ['rnd', 'nS', 'D0', 'light', 'gain', 'reach']) u[k] = born[k](t);
    u.src = [u.src[0] + born.sweep(t), u.src[1] - 0.25 * born.sweep(t)];
    const p = t < 1.05 ? t - 0.35 : t - 1.05;
    if (p > 0 && p < 1.1) { u.wav = 0.03 * Math.exp(-p * 2.1) * Math.min(1, p * 9); u.wavT = p; }
  }
  if (s.stage === 'song') {
    const beat = (s.clock * 1.6) % 1;
    u.beat = still ? 0 : Math.exp(-beat * 5) * between(s.t, 0.9, 1.6);
    u.S *= 1 + 0.012 * u.beat;
  }
  if (s.stage === 'land') {
    const t = s.t;
    m.dim.to = t < 1.05 ? 0.66 : 0;
    if (t < 0.34) {
      u.show = 1;
      const k = between(t, 0, 0.34);
      u.S *= 1 + 0.06 * Math.sin(k * 3.14) - k * 0.97;
      u.gain = m.gain.x * (1 + k * 1.5);
      u.tilt = [m.rx.x, m.ry.x + Math.PI * (m.flip.x + k * (m.flip.to ? 0.6 : 0.4))];
    }
    const f = clamp((t - 0.26) / 0.86, 0, 2);
    u.fly = t < 0.26 ? 0 : f < 1 ? f * f * (1.9 - 0.9 * f) + 1e-3 : 1 + (f - 1) * 0.86;
    if (t > 1.1) u.ringT = clamp((t - 1.1) / 1.25);
  }
  if (still) {
    const a = s.stage === 'hello' ? clamp(s.t / 0.2) : clamp(Math.abs(s.t / 0.1 - 1));
    u.show *= a;
    u.gain *= a;
  }
  send(u);
  gl.viewport(0, 0, canvas.width, canvas.height);
  gl.drawArrays(gl.TRIANGLES, 0, 3);
}
function fit() {
  const w = canvas.clientWidth, h = canvas.clientHeight;
  const d = Math.min(devicePixelRatio, 2, Math.sqrt(6e6 / (w * h)));
  canvas.width = Math.floor(w * d);
  canvas.height = Math.floor(h * d);
}

function go(stage, data = {}) {
  document.activeElement?.blur();
  if (stage === 'land' && (still || !data.to)) {
    document.documentElement.classList.add('out');
    return;
  }
  s.stage = stage;
  s.t = 0;
  document.body.dataset.stage = stage;
  for (const [k, v] of Object.entries(stages[stage])) m[k].to = v;
  if (stage === 'song') {
    $('#song h2').textContent = data.title;
    $('#song p').textContent = data.artist;
    if (data.cover) {
      const cover = new Image();
      cover.onload = () => {
        if (s.stage !== 'song') return;
        texture(1, cover);
        m.flip.to = 1;
        if (still) s.t = 0;
      };
      cover.src = data.cover;
    }
  }
  if (stage === 'land') P2 = data.to;
  want = $(`#${stage} button`);
}
// The player buttons come up under Start, so the second half of a double click would pick one.
for (const b of document.querySelectorAll('[data-post]')) b.addEventListener('click', (e) => e.detail < 2 && post(b.dataset.post));
addEventListener('pointermove', (e) => { pointer = [(e.clientX / innerWidth) * 2 - 1, (e.clientY / innerHeight) * 2 - 1]; });
addEventListener('keydown', () => document.documentElement.toggleAttribute('data-keys', true));
addEventListener('pointerdown', () => document.documentElement.removeAttribute('data-keys'));
// WebKit's own menu offers Reload, which would start the scene over.
addEventListener('contextmenu', (e) => e.preventDefault());
canvas.addEventListener('webglcontextlost', () => post('lost'));
addEventListener('resize', fit);

window.welcome = { go };
fit();
// One frame before ready, so the shader is compiled when the app shows the window.
frame(0);
post('ready');
let last = performance.now();
const loop = (now) => { frame(clamp((now - last) / 1000, 0, 0.05)); last = now; requestAnimationFrame(loop); };
requestAnimationFrame(loop);
