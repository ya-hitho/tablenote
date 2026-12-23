import { perlin3d } from "@vgpu/wgsl-std/noise/perlin";
import { hash2 } from "@vgpu/wgsl-std/hash";

struct Params { time: f32, aspect: f32, dark: f32 }
@group(0) @binding(0) var<uniform> params: Params;

@fragment fn main(@builtin(position) at: vec4f, @location(0) uv: vec2f) -> @location(0) vec4f {
  let t = params.time * 0.14;
  let p = vec2f((uv.x - 0.5) * params.aspect, uv.y) * 1.15;

  // Noise bent by noise folds into long, soft bands.
  let bend = vec2f(perlin3d(vec3f(p, t)), perlin3d(vec3f(p + 7.3, t * 1.2)));
  let q = p * vec2f(0.75, 1.5) + bend * 1.5;
  let band = 0.5 + 0.5 * perlin3d(vec3f(q, t * 0.8 + 3.0)) * 1.7;
  let glow = 0.5 + 0.5 * perlin3d(vec3f(q * 1.4 + 11.0, t + 9.0)) * 1.7;

  let deep = mix(vec3f(0.42, 0.86, 0.64), vec3f(0.03, 0.36, 0.22), params.dark);
  let green = mix(vec3f(0.56, 0.93, 0.64), vec3f(0.10, 0.56, 0.28), params.dark);
  let pale = mix(vec3f(0.86, 0.98, 0.80), vec3f(0.34, 0.76, 0.40), params.dark);
  var color = mix(deep, green, smoothstep(0.2, 0.7, band));
  color = mix(color, pale, smoothstep(0.5, 0.95, glow) * mix(0.85, 0.5, params.dark));

  // Gone before the bottom edge, along an uneven line, and lighter behind the words.
  let fall = 1.0 - smoothstep(0.0, 0.92, uv.y + bend.y * 0.3);
  let x = (uv.x - 0.5) * params.aspect;
  let words = 1.0 - 0.45 * exp(-(x * x * 5.0 + (uv.y - 0.6) * (uv.y - 0.6) * 8.0));
  var alpha = fall * words * mix(0.35, 1.0, smoothstep(0.15, 0.8, band)) * mix(0.5, 0.36, params.dark);
  alpha *= 1.0 - smoothstep(0.85, 1.0, uv.y);

  // A grain too fine to see keeps the fade from showing steps.
  alpha = clamp(alpha + (hash2(at.xy).x - 0.5) / 128.0 * step(0.004, alpha), 0.0, 1.0);
  return vec4f(color * alpha, alpha);
}
