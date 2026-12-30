const glsl = `#version 300 es
precision highp float;
out vec4 o;
uniform sampler2D note, cover;
uniform vec2 res, C, tilt, src, P1, P2;
uniform float reach, dpr, S, rnd, nS, D0, wav, wavT, light, gain, dim, show, fly, ringT, now, beat;

const float TAU = 6.2831853;
float hash(vec2 p) { return fract(sin(dot(p, vec2(12.9898, 78.233))) * 43758.5453); }
vec3 spectrum(float t) {
  vec3 d = (vec3(t) - vec3(.16, .5, .84)) / vec3(.21, .2, .22);
  return exp(-d * d);
}

float smax(float a, float b, float k) { float h = max(k - abs(a - b), 0.) / k; return max(a, b) + h * h * k * .25; }
float sd(vec2 p, float r_) {
  float r = mix(.56, 1., r_), m = mix(2.45, 2., r_);
  vec2 q = abs(p) - (1. - r), u = max(q, 0.);
  return pow(pow(u.x, m) + pow(u.y, m) + 1e-9, 1. / m) + min(smax(q.x, q.y, .35), 0.) - r;
}
vec2 slope(vec2 p, float r) { float m = mix(4.3, 2., r); vec2 a = abs(p) + 1e-4; return normalize(sign(p) * pow(a, vec2(m - 1.)) + 1e-6); }
float mask(vec2 q, float lod) {
  vec2 uv = q / nS * .5 + .5;
  if (any(lessThan(uv, vec2(0.))) || any(greaterThan(uv, vec2(1.)))) return 0.;
  return textureLod(note, uv, lod).r;
}
vec4 glass(vec2 p, float px) {
  float d = sd(p, rnd), s = -d, inside = smoothstep(px, -px, d);
  if (inside <= 0.) return vec4(0.);
  vec2 n = slope(p, rnd);
  float Rw = .245 + .6 * rnd, e = max(1. - s / Rw, 0.), corner = 2. * abs(n.x * n.y);
  float lean = n.x * n.y < 0. ? (n.x > 0. ? .85 * pow(corner, .7) : .3 * corner) : -.15 * corner;
  lean -= .24 * smoothstep(-.15, .4, p.x) * smoothstep(-.45, .1, p.y);
  float D = D0 * (1. + lean * (1. - rnd)) * pow(e, 1.6), cap = mix(.55, .8, rnd) * max(nS, .6);
  D /= pow(1. + pow(D / cap, 8.), .125);
  float disp = .72 * (1. - .8 * corner * (1. - rnd) * smoothstep(.13, .04, s)) * (1. - .45 * rnd);
  vec2 dome = p * dot(p, p) * .055 * D0 / .42;
  float r = length(p);
  vec2 rad = p / max(r, 1e-3);
  float w = wav * sin(r * 13. - wavT * 18.) * exp(-pow((r - wavT * 1.3) * 2.4, 2.));
  vec2 aim = vec2(.010, .004) + vec2(-tilt.y, tilt.x) * .10;
  vec3 M = vec3(0.), W = vec3(0.);
  const int N = 30;
  for (int i = 0; i < N; i++) {
    float t = (float(i) + .5) / float(N), Dl = D * (1. + disp * (t - .5));
    vec2 q = p - n * Dl - dome * (1. + 1.5 * (t - .5)) + rad * w * (1. + .5 * t) - aim * (t - .3);
    float cut = mix(.006, .048, t) * (1. - .75 * rnd);
    float m = mask(q, 1. + 4.6 * clamp(D / D0, 0., 1.)) * smoothstep(cut - .012, cut + .012, s);
    vec3 c = spectrum(t);
    M += c * m; W += c;
  }
  M = clamp(M / W * mix(1., 1.18, e), 0., 1.) * mix(.05, 1., light);
  vec3 body = vec3(.004, .010, .036) * (1. + 1.7 * smoothstep(-.2, 1.2, p.x + p.y)) + vec3(0., .012, .016) * smoothstep(.12, .0, s);
  vec3 col = body * (1. - M) + mix(vec3(.93, .925, .95), vec3(1.), e) * M;
  float g = dot(n, normalize(vec2(-1.) + tilt.yx * vec2(2.2, -2.2)));
  float tl = pow(max(g, 0.), 7.), br = pow(max(-g, 0.), 9.), side = pow(abs(n.x), 3.);
  float outer = exp(-pow((s - .006) / .006, 2.)), inner = exp(-pow((s - .112) / .011, 2.)), in2 = exp(-pow((s - .045) / .02, 2.));
  float dry = 1. - max(M.r, max(M.g, M.b));
  col += dry * (outer * vec3(.8, .78, .94) * (.35 + .65 * max(max(tl, br) * 1.4, side))
    + inner * (tl * vec3(.95, 1., 1.) * 1.25 + br * vec3(.75, .85, 1.) * .85 + side * vec3(.05, .13, .17))
    + in2 * (side * vec3(.03, .085, .11) + (tl + br) * vec3(.12, .2, .26)));
  vec2 hp = (p - vec2(-.52, -.08)) / vec2(.13, .3);
  col += exp(-dot(hp, hp) * 1.6) * rnd * vec3(.75, .92, .95) * .7;
  return vec4(clamp(col, 0., 1.), 1.) * inside;
}
vec4 sleeve(vec2 p, float px) {
  float d = sd(p, 0.), s = -d, inside = smoothstep(px, -px, d);
  if (inside <= 0.) return vec4(0.);
  vec2 n = slope(p, 0.);
  float e = pow(max(1. - s / .16, 0.), 1.8) * .34;
  vec3 col;
  for (int k = 0; k < 3; k++) {
    vec2 q = p - n * e * (1. + .22 * float(k - 1));
    col[k] = texture(cover, clamp(q * .5 + .5, .004, .996))[k];
  }
  float g = dot(n, normalize(vec2(-1., -1.) + tilt.yx * vec2(2.2, -2.2)));
  float tl = pow(max(g, 0.), 7.), br = pow(max(-g, 0.), 9.);
  col += exp(-pow((s - .006) / .006, 2.)) * (.25 + .75 * max(tl, br)) + exp(-pow((s - .1) / .012, 2.)) * (tl * .5 + br * .3);
  return vec4(clamp(col, 0., 1.), 1.) * inside;
}

vec3 U, V, Nn;
vec2 plate(vec2 p) {
  vec3 rd = vec3(p, -5.);
  float t = Nn.z * 5. / max(-dot(Nn, rd), 1e-4);
  vec3 hit = vec3(0., 0., 5.) + rd * t;
  return vec2(dot(hit, U), dot(hit, V));
}
vec3 edge3(float t) { vec3 d = (vec3(t) - vec3(.20, .60, .86)) / vec3(.30, .19, .21); return exp(-d * d); }
vec3 fan(vec2 p, float axis) {
  vec2 from = vec2(cos(axis), sin(axis)) * .1, v = p - from;
  float r = length(v), a = atan(v.y, v.x) - axis;
  a = mod(a + 3.14159, TAU) - 3.14159;
  vec3 sum = vec3(0.), norm = vec3(0.);
  const int N = 24;
  float split = .30 * smoothstep(.4, 5., r), w = .235;
  for (int i = 0; i < N; i++) {
    float l = (float(i) + .5) / float(N);
    float d = abs(a - (l - .5) * (.13 + split));
    vec3 c = edge3(l);
    sum += c * smoothstep(w, w * .62, d);
    norm += c;
  }
  sum /= norm;
  float k = a + now * .012;
  float shafts = .80 + .12 * sin(k * 43. + 2.1 * sin(k * 17.)) + .08 * sin(k * 97. + 1.7 * sin(k * 31.));
  float far = 1. / (1. + r * .30 + r * r * .035);
  return sum * vec3(1.95, 1.8, 2.15) * shafts * far * smoothstep(reach, reach * .55, r);
}
vec2 path(float t) { vec2 a = mix(C, P1, t), b = mix(P1, P2, t); return mix(a, b, t); }

vec3 flight(vec2 P) {
  float head = min(fly, 1.), best = 1e9, tn = 0.;
  for (int i = 0; i <= 28; i++) {
    float t = head * float(i) / 28.;
    vec2 e = P - path(t);
    float d = dot(e, e);
    if (d < best) { best = d; tn = t; }
  }
  float st = head / 28.;
  for (int i = 0; i < 6; i++) {
    st *= .5;
    vec2 e0 = P - path(max(tn - st, 0.)), e1 = P - path(min(tn + st, head));
    if (dot(e0, e0) < best) { best = dot(e0, e0); tn = max(tn - st, 0.); }
    if (dot(e1, e1) < best) { best = dot(e1, e1); tn = min(tn + st, head); }
  }
  vec2 dirv = normalize(path(min(tn + .01, 1.)) - path(max(tn - .01, 0.)) + 1e-4), e = P - path(tn);
  float side = dot(e, vec2(-dirv.y, dirv.x)), along = dot(e, dirv);
  float age = clamp((fly - tn) / .75, 0., 1.), w = mix(2.5, 13., age), open = 34. * age * sin(3.14159 * min(tn + .12, 1.));
  vec3 thread = vec3(0.), norm = vec3(0.);
  for (int i = 0; i < 14; i++) {
    float l = (float(i) + .5) / 14., d = (side - (l - .5) * open) / w;
    vec3 c = edge3(l);
    thread += c * exp(-d * d);
    norm += c;
  }
  vec3 glow = thread / norm * 2.4 * pow(1. - age, 1.5) * exp(-along * along / 60.);
  vec2 h = P - path(head);
  float r2 = dot(h, h), on = smoothstep(1.2, 1., fly);
  return glow + (vec3(1.) * exp(-r2 / 34.) * 2. + vec3(.75, .85, 1.) * 60. / (r2 + 90.) * .8) * on;
}
vec3 landing(vec2 P) {
  float r = length(P - P2), R0 = 330. * (1. - pow(1. - ringT, 3.)), w = mix(5., 34., ringT);
  vec3 ring;
  for (int k = 0; k < 3; k++) { float x = (r - R0 - float(1 - k) * w * .55) / w; ring[k] = exp(-x * x); }
  return ring * pow(1. - ringT, 2.) * .75 + exp(-r * r / 420.) * pow(1. - ringT, 1.4) * vec3(1.6) + vec3(.7, .82, 1.) * exp(-r / 90.) * pow(1. - ringT, 2.2) * .8;
}

void main() {
  vec2 P = vec2(gl_FragCoord.x, res.y - gl_FragCoord.y) / dpr;
  float jit = hash(gl_FragCoord.xy);
  vec3 add = vec3(0.);
  vec4 top = vec4(0.);
  float words = 0.;

  if (show > 0.) {
    vec2 p = (P - C) / S;
    float cx = cos(tilt.x), sx = sin(tilt.x), cy = cos(tilt.y), sy = sin(tilt.y);
    U = vec3(cy, 0., -sy); V = vec3(sx * sy, cx, sx * cy); Nn = vec3(cx * sy, -sx, cx * cy);
    bool back = Nn.z < 0.;
    if (back) { Nn = -Nn; U = -U; words = smoothstep(.7, .8 + .3 * length(vec2(p.x, 2.)), p.y); }

    const int R = 44;
    const float FAR = 2.75;
    vec2 v = p - src;
    float len = length(v);
    if (gain > .001) {
      if (back) {
        vec3 sum = vec3(0.);
        for (int i = 0; i < R; i++) {
          float t = (float(i) + jit) / float(R), s = exp(-t * FAR);
          vec2 q = plate(src + v * s);
          float in_ = smoothstep(1.02, .90, max(abs(q.x), abs(q.y)));
          if (in_ <= 0.) continue;
          float lod = log2(max(512. * len * s * FAR / float(R), 1.)) - .2;
          sum += pow(textureLod(cover, clamp(q * .5 + .5, 0., 1.), lod).rgb, vec3(1.7)) * in_ * exp(-t * 1.25);
        }
        add += sum / float(R) * gain * 3.9 * smoothstep(9., 1.5, len);
      } else {
        add += (fan(p, -.62 + src.x * .55) + fan(p, 2.94 + src.x * .55) * .9) * gain;
      }
      float d0 = sd(p, 0.);
      vec3 mood = back ? pow(textureLod(cover, vec2(.5), 7.).rgb, vec3(1.4)) * 1.6 : vec3(.55, .68, 1.);
      add += mood * exp(-max(d0, 0.) * 2.8) * (back ? .22 : .30) * gain;
    }
    vec2 q = plate(p);
    float px = 1.2 / (S * dpr);
    vec4 face = back ? sleeve(q, px) : glass(q, px);
    float edge = 0.;
    for (int i = 1; i <= 6; i++) {
      vec2 off = -vec2(Nn.x, Nn.y) * .026 * float(i);
      edge = max(edge, smoothstep(px * 2., -px * 2., sd(plate(p - off), back ? 0. : rnd)));
    }
    vec3 side = mix(vec3(.05, .07, .12), vec3(.6, .72, .95), pow(abs(Nn.x) + abs(Nn.y), 2.));
    top = vec4(side, 1.) * edge * (1. - face.a) + face;
    top *= show;
    add *= 1. - top.a;
  }

  if (fly > 0. && fly < 1.6) add += flight(P);
  if (ringT > 0. && ringT < 1.) add += landing(P);
  add *= 1. + .16 * beat;
  float lit = max(add.r, max(add.g, add.b));
  add *= mix(1., .3 * (1. - exp(-lit / .3)) / max(lit, .001), words);
  add = 1. - exp(-add * 1.25);
  add += (jit - .5) / 255. * step(.002, max(add.r, max(add.g, add.b)));
  o = vec4(add * (1. - top.a) + top.rgb, max(dim * (1. - top.a) + top.a, 0.));
}
`;
