// The liquid in DownDelta, shared by the Windows and Android apps.
// Every shape is a distance field. Streams and the pool are joined with a smooth
// minimum, then lit as rounded 3D bodies. Lengths are in points, y goes down.
#ifdef GL_ES
precision highp float;
#endif
#ifdef MODERN
out vec4 o_color;
#define RESULT o_color
#else
#define RESULT gl_FragColor
#endif

uniform vec3 u_view;      // lower left corner in pixels, pixels per point
uniform vec2 u_size;
uniform vec4 u_vessel;    // left, top, right, bottom
uniform vec4 u_state;     // where streams start, level 0-1, wave height 0-1, clock
uniform vec4 u_stream[4]; // x at the top, x at the vessel, radius, distance flowed
uniform vec3 u_tint[4];      // colour of each stream where it starts
uniform vec3 u_tint_low[4];  // and where it arrives
uniform vec3 u_pool[3];      // colours in the vessel, left to right, at the surface
uniform vec3 u_pool_low[3];  // and at the bottom
uniform vec2 u_cuts;      // where one colour gives way to the next, 0-1
uniform float u_dark;
uniform vec4 u_ground;    // painted behind everything when its alpha is 1

//
// Description : Array and textureless GLSL 2D simplex noise function.
//      Author : Ian McEwan, Ashima Arts.
//  Maintainer : stegu
//     Lastmod : 20110822 (ijm)
//     License : Copyright (C) 2011 Ashima Arts. All rights reserved.
//               Distributed under the MIT License. See LICENSE file.
//               https://github.com/ashima/webgl-noise
//               https://github.com/stegu/webgl-noise
// 
vec3 mod289(vec3 x) {
  return x - floor(x * (1.0 / 289.0)) * 289.0;
}
vec2 mod289(vec2 x) {
  return x - floor(x * (1.0 / 289.0)) * 289.0;
}
vec3 permute(vec3 x) {
  return mod289(((x*34.0)+10.0)*x);
}
float snoise(vec2 v)
  {
  const vec4 C = vec4(0.211324865405187,  // (3.0-sqrt(3.0))/6.0
                      0.366025403784439,  // 0.5*(sqrt(3.0)-1.0)
                     -0.577350269189626,  // -1.0 + 2.0 * C.x
                      0.024390243902439); // 1.0 / 41.0
// First corner
  vec2 i  = floor(v + dot(v, C.yy) );
  vec2 x0 = v -   i + dot(i, C.xx);
// Other corners
  vec2 i1;
  //i1.x = step( x0.y, x0.x ); // x0.x > x0.y ? 1.0 : 0.0
  //i1.y = 1.0 - i1.x;
  i1 = (x0.x > x0.y) ? vec2(1.0, 0.0) : vec2(0.0, 1.0);
  // x0 = x0 - 0.0 + 0.0 * C.xx ;
  // x1 = x0 - i1 + 1.0 * C.xx ;
  // x2 = x0 - 1.0 + 2.0 * C.xx ;
  vec4 x12 = x0.xyxy + C.xxzz;
  x12.xy -= i1;
// Permutations
  i = mod289(i); // Avoid truncation effects in permutation
  vec3 p = permute( permute( i.y + vec3(0.0, i1.y, 1.0 ))
		+ i.x + vec3(0.0, i1.x, 1.0 ));
  vec3 m = max(0.5 - vec3(dot(x0,x0), dot(x12.xy,x12.xy), dot(x12.zw,x12.zw)), 0.0);
  m = m*m ;
  m = m*m ;
// Gradients: 41 points uniformly over a line, mapped onto a diamond.
// The ring size 17*17 = 289 is close to a multiple of 41 (41*7 = 287)
  vec3 x = 2.0 * fract(p * C.www) - 1.0;
  vec3 h = abs(x) - 0.5;
  vec3 ox = floor(x + 0.5);
  vec3 a0 = x - ox;
// Normalise gradients implicitly by scaling m
// Approximation of: m *= inversesqrt( a0*a0 + h*h );
  m *= 1.79284291400159 - 0.85373472095314 * ( a0*a0 + h*h );
// Compute final noise value at P
  vec3 g;
  g.x  = a0.x  * x0.x  + h.x  * x0.y;
  g.yz = a0.yz * x12.xz + h.yz * x12.yw;
  return 130.0 * dot(m, g);
}
// ---- End of the simplex noise

const float WALL = 5.0;

float smin(float a, float b, float k) {
  float h = max(k - abs(a - b), 0.0) / k;
  return min(a, b) - h * h * k * 0.25;
}

/// A vessel open at the top: rounded below, straight above.
float vessel(vec2 p, float inset) {
  vec2 lo = u_vessel.xy + inset, hi = u_vessel.zw - inset;
  lo.y -= 4000.0;
  float r = min(54.0, (u_vessel.w - u_vessel.y) * 0.46) - inset;
  vec2 q = abs(p - (lo + hi) * 0.5) - (hi - lo) * 0.5 + r;
  return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
}

float surface(float x) {
  float full = u_vessel.w - WALL - u_vessel.y - 14.0;
  float y = u_vessel.w - WALL - full * u_state.y;
  float t = u_state.w, mid = abs(x - (u_vessel.x + u_vessel.z) * 0.5);
  float wave = sin(x * 0.021 + t * 1.7) * 2.2 + sin(x * 0.047 - t * 2.6) * 1.1;
  wave += sin(mid * 0.12 - t * 9.0) * 3.0 * exp(-mid * 0.016); // rings where it pours in
  return y + wave * u_state.z;
}

/// Distance to the liquid, and the radius its edge is rounded with.
vec2 liquid(vec2 p) {
  float top = surface(p.x);
  float streams = 1e4, round_ = 8.0;
  for (int i = 0; i < 4; i++) {
    vec4 s = u_stream[i];
    if (s.z < 0.3) continue;
    float span = u_vessel.y + 6.0 - u_state.x;
    float t = clamp((p.y - u_state.x) / span, 0.0, 1.0);
    float ease = t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
    float slope = (s.y - s.x) * 30.0 * t * t * (1.0 - t) * (1.0 - t) / span;
    float x = mix(s.x, s.y, ease);
    float along = p.y + abs(x - s.x) - s.w;
    float r = s.z * (1.0 + (0.10 * sin(along * 0.021) + 0.05 * sin(along * 0.047 + 1.0)) * u_state.z);
    float d = abs(p.x - x) / sqrt(1.0 + slope * slope) - r;
    if (d < streams) round_ = r;
    streams = smin(streams, d, 7.0);
  }
  streams = max(streams, max(u_state.x - p.y, p.y - top - 12.0));
  float pool = max(vessel(p, WALL), top - p.y);
  float d = smin(streams, pool, 26.0);
  d = max(d, min(vessel(p, WALL), p.y - u_vessel.y)); // never through the glass
  return vec2(d, mix(round_, 15.0, smoothstep(-16.0, 10.0, p.y - top)));
}

vec3 tint(vec2 p, float swirl) {
  vec3 sum = vec3(0.0);
  float all = 1e-5;
  for (int i = 0; i < 4; i++) {
    vec4 s = u_stream[i];
    if (s.z < 0.3) continue;
    float t = clamp((p.y - u_state.x) / (u_vessel.y + 6.0 - u_state.x), 0.0, 1.0);
    float ease = t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
    float w = exp(-abs(p.x + swirl * 4.0 - mix(s.x, s.y, ease)) * 0.30);
    sum += mix(u_tint[i], u_tint_low[i], clamp(t * 1.15 - 0.1 + swirl * 0.16, 0.0, 1.0)) * w;
    all += w;
  }
  float x = (p.x - u_vessel.x) / (u_vessel.z - u_vessel.x);
  float down = clamp((p.y - surface(p.x)) / (u_vessel.w - surface(p.x)) * 0.9 + 0.12 + swirl * 0.34, 0.0, 1.0);
  vec3 left = mix(u_pool[0], u_pool_low[0], down), right = mix(u_pool[2], u_pool_low[2], down);
  float soft_ = 0.10, bend = swirl * 0.07;
  float a = u_cuts.x <= 0.001 ? 1.0 : u_cuts.x >= 0.999 ? 0.0 : smoothstep(-soft_, soft_, x + bend - u_cuts.x);
  float b = u_cuts.y <= 0.001 ? 1.0 : u_cuts.y >= 0.999 ? 0.0 : smoothstep(-soft_, soft_, x + bend - u_cuts.y);
  // An empty middle part must not show where the outer two meet.
  vec3 middle = mix(right, mix(u_pool[1], u_pool_low[1], down), smoothstep(0.0, 0.06, u_cuts.y - u_cuts.x));
  vec3 pool = mix(mix(left, middle, a), right, b);
  // Halfway between two strong colours is grey, so lean to violet instead.
  float meet = 4.0 * max(a * (1.0 - a), b * (1.0 - b)) * step(0.1, distance(u_pool[0], u_pool[2]));
  pool += meet * vec3(0.02, -0.10, 0.20);
  float deep = smoothstep(-26.0, 14.0, p.y - surface(p.x));
  return mix(sum / all, pool, all > 0.001 ? deep : 1.0);
}

vec4 over(vec4 top, vec4 under) {
  return top + under * (1.0 - top.a);
}

void main() {
  vec2 p = (gl_FragCoord.xy - u_view.xy) / u_view.z;
  p.y = u_size.y - p.y;
  float px = u_view.z;
  float t = u_state.w;
  vec4 c = vec4(u_ground.rgb * u_ground.a, u_ground.a);

  // Coloured light that falls through the vessel onto the ground.
  float half_ = (u_vessel.z - u_vessel.x) * 0.5;
  vec2 f = vec2((p.x - (u_vessel.x + u_vessel.z) * 0.5) / half_, (p.y - u_vessel.w) / 24.0);
  float fall = smoothstep(1.0, 0.55, abs(f.x)) * smoothstep(1.0, 0.0, f.y) * step(0.0, f.y);
  float a = fall * mix(0.26, 0.22, u_dark) * smoothstep(0.0, 0.3, u_state.y);
  c = over(vec4(tint(vec2(p.x, u_vessel.w - 8.0), 0.0) * a, a), c);

  // Glass behind the liquid.
  float glass = vessel(p, 0.0);
  float rim = u_vessel.y - p.y;
  float body = clamp(0.5 - max(glass, rim) * px, 0.0, 1.0);
  a = body * mix(0.55, 0.05, u_dark);
  c = over(vec4(vec3(a), a), c);

  vec2 q = liquid(p);
  float cover = clamp(0.5 - q.x * px, 0.0, 1.0);
  if (cover > 0.0) {
    vec2 e = vec2(0.5, 0.0);
    vec2 grad = vec2(liquid(p + e.xy).x - liquid(p - e.xy).x, liquid(p + e.yx).x - liquid(p - e.yx).x);
    float deep = smoothstep(-20.0, 20.0, p.y - surface(p.x));
    float swirl = snoise(vec2(p.x * 0.008, p.y * 0.016 - t * 0.35)) + 0.5 * snoise(vec2(p.x * 0.02 + t * 0.2, p.y * 0.03 - t * 0.5));
    float k = 1.0 - clamp(-q.x / q.y, 0.0, 1.0);
    vec2 side = grad / max(length(grad), 1.0) * k;
    side += deep * 0.10 * vec2(snoise(p * 0.018 + vec2(t * 0.3, 0.0)), snoise(p * 0.018 + vec2(40.0, -t * 0.25)));
    vec3 n = normalize(vec3(side, sqrt(max(1.0 - dot(side, side), 0.02))));

    vec3 base = tint(p, swirl);
    vec3 light = normalize(vec3(-0.45, -0.75, 0.62));
    float lit = dot(n, light);
    vec3 col = base * (0.66 + 0.42 * max(lit, 0.0));
    // Light gathers on the far side of a clear body, as in a marble.
    col += base * 0.45 * pow(max(dot(n, normalize(vec3(0.5, 0.75, 0.45))), 0.0), 3.0);
    // Deeper liquid lets less light through; the top is bright.
    float down = (p.y - surface(p.x)) / (u_vessel.w - u_vessel.y);
    col *= mix(1.0, mix(1.16, 0.74, clamp(down * 1.3, 0.0, 1.0)) + 0.07 * swirl, deep);
    col += base * 0.35 * deep * smoothstep(9.0, 3.0, abs(p.y - surface(p.x) - 9.0));
    float gleam = pow(max(dot(n, normalize(light + vec3(0.0, 0.0, 1.0))), 0.0), 70.0);
    float window_ = smoothstep(0.50, 0.62, -n.y * 0.75 - n.x * 0.5) * smoothstep(0.95, 0.72, k);
    col += vec3(1.0) * (gleam * 0.75 + window_ * 0.30);
    float other = smoothstep(0.42, 0.56, n.x * 0.7 - n.y * 0.5) * smoothstep(0.95, 0.72, k);
    col += vec3(1.0) * other * 0.26 * (1.0 - deep);
    col = mix(col, base * 0.55, 0.35 * pow(k, 6.0));
    c = over(vec4(clamp(col, 0.0, 1.0) * cover, cover), c);
  }

  // Glass in front: a bright edge, a long reflection and the lip.
  float shell = clamp(0.5 - max(max(glass, -glass - 2.0), rim) * px, 0.0, 1.0);
  float facing = 0.55 + 0.45 * smoothstep(u_vessel.w, u_vessel.y, p.y);
  a = shell * facing * mix(0.85, 0.42, u_dark);
  vec3 edge = mix(vec3(0.60, 0.65, 0.85), vec3(0.82, 0.87, 1.00), u_dark);
  c = over(vec4(edge * a, a), c);
  float lip = clamp(1.0 - abs(p.y - u_vessel.y) * px * 0.7, 0.0, 1.0) * step(vessel(p, 0.0), 0.0) * (1.0 - cover);
  a = lip * mix(0.55, 0.22, u_dark);
  c = over(vec4(edge * a, a), c);
  float streak = smoothstep(2.0, 0.0, abs(vessel(p, 11.0)) - 0.6) * smoothstep(10.0, 34.0, p.y - u_vessel.y);
  a = body * streak * smoothstep(0.32, 0.0, (p.x - u_vessel.x) / (half_ * 2.0)) * 0.5;
  c = over(vec4(vec3(a), a), c);
  RESULT = c;
}
