/// Inline MSL keeps the app and Pixelbook self-contained when relocated.
/// The fragment uses pixel coordinates, elapsed time, caret progress and appearance.
enum HeroScene {
    static let source = #"""
        // Lil Code welcome film. One full-screen triangle, no textures or frame history.
        // Render to BGRA8Unorm. The fragment outputs opaque sRGB presentation values.
        // params = (pixel width, pixel height, elapsed seconds, focus progress).
        // At 4.2 seconds all movement stops. Focus can interrupt the film at any time.

        #include <metal_stdlib>
        using namespace metal;

        vertex float4 heroVertex(uint id [[vertex_id]]) {
            return float4(float2((id << 1) & 2, id & 2) * 2.0 - 1.0, 0.0, 1.0);
        }

        namespace Aperture {
        float square(float v) {
            return v * v;
        }

        float gaussian(float v) {
            return exp2(-v * v);
        }

        float ramp(float lo, float hi, float x) {
            return smoothstep(0.0, 1.0, (x - lo) / (hi - lo));
        }

        float hash(float2 p) {
            float3 q = fract(p.xyx * float3(0.1031, 0.1030, 0.0973));
            q += dot(q, q.yzx + 33.33);
            return fract((q.x + q.y) * q.z);
        }

        float valueNoise(float2 p) {
            float2 cell = floor(p);
            float2 f = fract(p);
            f = f * f * (3.0 - 2.0 * f);
            return mix(mix(hash(cell), hash(cell + float2(1, 0)), f.x),
                mix(hash(cell + float2(0, 1)), hash(cell + 1.0), f.x), f.y);
        }

        float2 octaveStep(float2 v) {
            return float2(1.65 * v.x - 1.25 * v.y, 1.25 * v.x + 1.65 * v.y);
        }

        float fractalNoise(float2 p) {
            float v = 0.0;
            float a = 0.516;
            for (int i = 0; i < 5; ++i) {
                v += a * valueNoise(p);
                p = octaveStep(p) + 13.4;
                a *= 0.5;
            }
            return v;
        }

        float stars(float2 p, float scale, float spread) {
            float2 id = floor(p * scale);
            float2 star = float2(hash(id + 231.0), hash(id - 151.0));
            float2 d = (fract(p * scale) - 0.2 - 0.6 * star) / spread;
            float v = hash(id);
            return ramp(0.88, 1.0, v) * exp2(-dot(d, d));
        }

        // High ribbons of light, each layer sampled at a different distance above the valley.
        float3 aurora(float2 p, float time) {
            // The lowest possible ribbon edge is 0.132 in horizon coordinates.
            // Skip the full atmospheric integration for rays below it.
            if (p.y < 0.132) return float3(0);
            float3 sum = float3(0);
            float x = p.x;
            float y = p.y;
            for (int i = 0; i < 17; ++i) {
                float u = float(i) / 16.0;
                float w = x * (1.0 - 0.28 * u) + 0.5 * u + 0.115 * time;
                float v = valueNoise(float2(3.5 * w + 1.2 * u, 1.5 * u + time * 0.24));
                float crest = 0.355 + 0.18 * cos(3.5 * w + u * 5.0 - 1.75) + 0.123 * v
                              + 0.022 * sin(13.0 * w + v * 3.0 + u * 3.0);
                float h = y - crest;
                float ribbon = ramp(-0.021, 0.012, h) * exp2(-abs(h) * 14.0);
                float streak = valueNoise(float2(w * 148.0 - h * 32.0, 4.0 * u));
                float edge = 0.38 + 0.57 * valueNoise(float2(w * 20.0, u * 2.0)) + streak * 0.42;
                float3 c = mix(float3(0.04, 0.97, 0.97), float3(0.55, 0.25, 1.0), ramp(-1.25, -0.15, x) + 0.16 * h);
                c = mix(c, float3(1.0, 0.29, 0.56), ramp(0.28, 1.8, x));
                sum += c * ribbon * edge * (0.10 + 0.12 * square(v)) * ramp(-0.08, 0.34, u) * ramp(1.1, 0.66, u);
            }
            return sum;
        }

        float3 skyColor(float2 p, float time, float dark) {
            float x = p.x, y = p.y;
            float nebula = fractalNoise(float2(x * 2.0 + time * 0.09, y * 4.0 + x * 0.95));
            float clouds = fractalNoise(float2(x * 3.0 - time * 0.07, y * 10.0 + nebula * 3.1));
            float3 dusk = mix(float3(0.23, 0.36, 1.0), float3(0.99, 0.265, 0.51), ramp(-0.72, 0.73, x));
            float3 base = mix(float3(0.38, 0.415, 0.695), float3(0.032, 0.035, 0.126), dark);
            float3 sky = base + (0.16 * nebula + 0.14 * clouds) * float3(0.45, 0.24, 0.93);
            float sun = gaussian((x - 0.87) * 3.3);
            float left = gaussian((x + 0.7) * 4.1);
            float3 pink = float3(1.0, 0.49, 0.26);
            sky += dusk * (0.22 + clouds * 0.5) * exp2(-y * 4.0);
            sky += float3(0.95, 0.72, 0.99) * gaussian((y - 0.072) * 10.0) * (0.43 + 0.16 * clouds);
            sky += pink * sun * gaussian((y - 0.172) * 7.0) * (1.1 + clouds * 0.5);
            sky += float3(0.2, 0.85, 1.0) * left * gaussian((y - 0.18) * 6.0) * (0.82 + clouds * 0.35);
            sky += (aurora(p, time) + 0.42 * float3(0.1, 0.07, 0.42) * clouds) * (0.55 + 0.48 * dark);
            sky += (stars(p, 68.0, 0.111) * 0.66 + stars(p - 10.0, 25.0, 0.033)) * (0.36 + 0.52 * dark)
                   * ramp(0.11, 0.42, y);

            // A thin crescent backlights the atmosphere above the sunlit ridge.
            float2 moon = p - float2(0.559, 0.415);
            float r = length(moon);
            float radius = 0.120;
            float h = r - radius;
            float daylight = saturate(dot(moon / max(r, 0.001), float2(-0.64, -0.768)));
            float3 gleam = float3(1.0, 0.63, 0.43) * daylight;
            sky += gleam * (0.17 * gaussian(h * 16.0) + 0.52 * gaussian(h * 79.0));
            float3 planet = base * 0.57 + float3(0.20, 0.12, 0.31) * 0.71;
            if (h < 0.006) {
                float2 sphere = moon / float2(radius);
                float z = sqrt(saturate(1.0 - dot(sphere, sphere)));
                float3 normal = float3(sphere, z);
                float2 uv = float2(atan2(normal.x, normal.z), asin(clamp(normal.y, -1.0, 1.0)));
                float swirls = fractalNoise(uv * float2(2.0, 5.0) + 0.16 * time);
                float bands = fractalNoise(float2(uv.x * 3.0, uv.y * 12.0 + swirls * 2.0 - uv.x * 2.8));
                float light = dot(normal, normalize(float3(-0.42, -0.52, -2.1)));
                float bounce = saturate(0.5 + 0.5 * dot(normal, normalize(float3(0.28, 0.64, -0.7))));
                planet += (0.08 * swirls + 0.14 * bands) * float3(0.93, 0.46, 0.71);
                planet += float3(0.27, 0.33, 0.89) * bounce * 0.16;
                planet += float3(1.0, 0.42, 0.19) * smoothstep(-0.11, 0.22, light) * (0.54 + 0.84 * bands);
                planet += float3(0.54, 0.16, 0.46) * 0.38 * pow(daylight, 2.0) * gaussian(h * 14.0);
            }
            planet += (0.4 * gaussian(h * 42.0) + 1.1 * gaussian(h * 192.0)) * gleam;
            planet += float3(0.45, 0.27, 0.58) * 0.44 * gaussian(h * 170.0);
            sky = mix(sky, planet, ramp(0.0015, -0.0015, h));
            sky += gleam * 0.83 * gaussian(h * 500.0);
            return sky;
        }

        // Project a stack of folded rock ridges at increasing depth. The bound on
        // the fractal's five weights is 0.955, so entire sky samples can skip noise.
        float2 ridgeProfile(float x, float z) {
            float masses = 0.38 + 0.62 * square(cos((z - 0.134) * 10.2));
            float valleyWidth = ramp(1.03 - 0.91 * z, 1.8 - 0.92 * z, abs(x + 0.095 * sin(z * 11.0)));
            float slope = 0.035 + valleyWidth * 0.296 + 0.098 * z;
            return float2(slope * masses, -0.088 * (1.0 - z));
        }

        float ridgeHeight(float x, float z, float travel, float2 profile) {
            float lateral = x * (1.0 + z) + travel * (0.12 + 0.25 * z);
            float2 q = float2(lateral * 3.1, z * 7.3);
            float v = 0.0;
            float a = 0.54;
            for (int i = 0; i < 5; ++i) {
                float s = 1.0 - abs(valueNoise(q) * 2.0 - 1.0);
                v += a * s * s;
                q = octaveStep(q) + 7.8;
                a *= 0.444;
            }
            return profile.x * (0.38 + v * 1.47) + profile.y;
        }

        float ridgeHeight(float x, float z, float travel) {
            return ridgeHeight(x, z, travel, ridgeProfile(x, z));
        }

        float3 landscape(float2 p, float time, float travel, float dark) {
            float3 sky = skyColor(p, time, dark);
            float x = p.x;
            float y = p.y;
            // March front to back, stopping at the first height-field crossing.
            // Interpolate the hit before looking up its normal and atmospheric haze.
            for (int i = 0; i <= 32; ++i) {
                float z = float(i) / 32.0;
                float2 profile = ridgeProfile(x, z);
                constexpr float maxHeight = 0.38 + 0.955 * 1.47;
                if (maxHeight * profile.x + profile.y < y) continue;
                float d = ridgeHeight(x, z, travel, profile) - y;
                if (d >= 0.0) {
                    float last = i > 0 ? ridgeHeight(x, z - 1.0 / 32.0, travel) - y : -0.03;
                    z -= d / max(d - last, 0.0001) / 32.0;
                    float h = ridgeHeight(x, z, travel);
                    float h1 = ridgeHeight(x + 0.004, z, travel);
                    float h2 = ridgeHeight(x, z + 0.0031, travel);
                    float3 n = normalize(float3(3.0 * (h - h1), 0.004 * 5.0, h - h2));
                    float rim = saturate(dot(n, normalize(float3(-sign(x), 0.31, 0.73))));
                    float snow = smoothstep(0.08, 0.36, y) * 0.65 + 0.35 * fractalNoise(float2(x * 43.0, y * 97.0));
                    float3 rimColor = mix(float3(0.27, 0.63, 1.0), float3(1.0, 0.46, 0.54), ramp(-0.62, 0.77, x));
                    float3 rock = mix(float3(0.157, 0.163, 0.33), float3(0.011, 0.009, 0.043), dark);
                    rock += rimColor * rim * rim * snow * 0.58;
                    rock += float3(0.094, 0.091, 0.22) * z;
                    float fog = z * z * 0.73 + 0.32 * exp2(-y * 17.0);
                    return mix(rock, sky, saturate(fog));
                }
            }
            return sky;
        }

        float3 environment(float2 p, float time, float travel, float dark, float form) {
            float2 q = p + float2(0.0, 0.125);
            float depth = max(0.0, -q.y);
            if (q.y >= 0.0) return landscape(q * (1.0 - travel * 0.08), time, travel, dark);
            float chop = valueNoise(float2(q.x * 16.0 + time * 0.17, depth * 184.0 - time * 2.5)) - 0.5;
            float wave = valueNoise(float2(q.x * 47.0 + chop * 2.0, depth * 370.0 + time * 2.0)) - 0.5;
            float water = ramp(0.0, 0.024, depth);
            q.y = abs(q.y) + water * (0.014 + depth * 0.26) * (chop + 0.48 * wave);
            q.x += water * wave * 0.038;
            q *= 1.0 - travel * 0.08;
            float3 land = landscape(q, time, travel, dark);
            float caustic = ramp(0.10, 0.76, chop + wave * 0.57);
            float3 reflection = land * float3(0.53, 0.59, 0.75) + caustic * 0.30 * float3(0.42, 0.51, 1.0);

            // Broken specular reflection on the lake. The wave slope displaces all three
            // pieces together, while rougher water scatters the faint outer caustics.
            float2 v = float2(p.x, -0.434 - p.y);
            float rough = 0.032 + 0.127 * depth;
            v.x += rough * (1.63 * chop + wave);
            v.y += rough * (0.48 * chop + 0.32 * wave);
            float2 a = abs(v) - float2(0.14, 0.122);
            float2 b = float2(0.121, -0.122);
            float bar = length(a - b * saturate(dot(a, b) / dot(b, b)));
            float2 end = float2(0.06, 0.212);
            float blade = length(v - end * clamp(dot(v, end) / dot(end, end), -1.0, 1.0));
            float3 color = float3(0.57, 0.31, 1.0) * gaussian(blade * 31.0);
            color += float3(0.73, 0.89, 1.0) * gaussian(bar * 26.0);
            color += float3(0.20, 0.14, 0.66) * gaussian(blade * 8.0);
            float ray = (0.25 + 0.67 * caustic + 0.37 * wave);
            reflection += color * ray * form * ramp(0.038, 0.112, depth);
            float glitter = gaussian((p.x - 0.555 + 0.19 * chop) * 13.0);
            reflection += float3(1.0, 0.52, 0.34) * glitter * caustic * 0.37;
            reflection += float3(0.21, 0.82, 1.0) * caustic * gaussian((p.x + 0.665 + 0.19 * wave) * 9.0) * 0.36;
            return mix(land, reflection, water);
        }

        // Crown glass with a polished, inward-facing bevel. Solar and sky light run down
        // the opposite edges. The refraction shifts at a different rate than the face.
        float3 prism(float2 p, float e, float3 base, float dark, float show, float t) {
            float s = sign(p.x - 0.28 * p.y);
            float v = p.y * s;
            float b = max(e, 0.0);
            float3 horizon = mix(float3(0.15, 0.54, 1.0), float3(1.0, 0.24, 0.44), 0.5 + 0.5 * s);
            float3 edgeTint = mix(horizon, float3(0.59, 0.35, 1.0), 0.45);

            float bend = 1.62 * b + 0.83 * v + 0.79 * show;
            float3 pane = mix(base, mix(float3(0.705, 0.694, 0.85), float3(0.034, 0.029, 0.083), dark), 0.93);
            pane += (dark - 0.25) * 0.113 * edgeTint * gaussian((bend - 0.47) * 3.0);
            pane += (dark - 0.42) * 0.31 * horizon * gaussian((b - 0.06) * 4.0) * gaussian((p.y - 0.06) * 2.0);
            float curved = b - 0.73 - 0.33 * show + 0.27 * v - 0.5 * v * v;
            pane += float3(0.75, 0.85, 1.0) * 0.046 * gaussian(curved * 5.0);
            pane += float3(0.55, 0.72, 1.0) * 0.078 * ramp(-0.035, 0.0, curved) * gaussian(curved * 2.0);
            float eclipse = b - 0.18 - 0.28 * show + 0.26 * v - 0.19 * v * v;
            pane += (edgeTint * 0.18 + 0.03) * gaussian(eclipse * 7.0);
            pane += (0.018 + 0.09 * edgeTint) * ramp(0.0, 0.004, eclipse) * gaussian(eclipse * 18.0);
            float caustic = b - 0.086 - 0.012 * cos(v * 6.0 + show * 6.0) + 0.035 * v;
            pane += 0.43 * edgeTint * gaussian(caustic * 48.0) * gaussian((v + 0.23 - 0.75 * show) * 4.0);
            float opacity = ramp(0.068, 0.066, b);
            float arc = (b - 0.032) * 30.0;
            float3 polished = pane * 0.47 + edgeTint * (0.16 + 0.15 * arc);
            float reflection = arc + 0.32 * v - 0.12 * sin(v * 7.0 + t * 4.0);
            polished += float3(0.69, 0.82, 1.0) * 0.62 * gaussian((reflection + 0.57) * 5.0);
            polished += horizon * 0.42 * gaussian((reflection - 0.29) * 5.0);
            polished += float3(1.0, 0.9, 0.88) * (0.18 + 0.57 * gaussian((v + 0.31 - 0.76 * show) * 4.0))
                        * gaussian((b - 0.064) * 389.0);
            polished += float3(0.61, 0.72, 1.0) * 0.36 * gaussian((b - 0.05) * 353.0);
            pane = mix(pane, polished, opacity);
            pane += float3(0.49, 0.32, 0.91) * 0.67 * gaussian((b - 0.009) * 83.0);
            pane += 0.06 * edgeTint * gaussian((b - 0.14) * 6.0);
            return pane;
        }

        float3 apertureLight(float2 p, float edge, float dark, float t) {
            float s = sign(p.x - 0.28 * p.y);
            float3 triad =
                float3(gaussian((edge - 0.006) * 208.0), gaussian(edge * 265.0), gaussian((edge + 0.006) * 207.0));
            float3 tint = mix(float3(0.36, 0.57, 1.0), float3(0.95, 0.43, 0.47), 0.5 + 0.5 * s);
            float hot = gaussian((p.y * s - 0.42 + 2.1 * t) * 7.7);
            float3 halo = 0.78 * triad + 0.83 * float3(0.92, 0.91, 1.0) * gaussian(edge * 435.0);
            halo += tint * (0.16 + 0.43 * hot) * gaussian(edge * 19.0);
            halo += float3(0.66, 0.46, 0.97) * 0.42 * gaussian(edge * 71.0);
            halo += float3(0.89, 0.73, 0.95) * 0.85 * hot * gaussian(edge * 9.0);
            return halo * mix(0.58, 1.0, dark);
        }

        namespace Crystal {
        float2 spin(float2 p, float a) {
            float c = cos(a), s = sin(a);
            return float2(p.x * c - p.y * s, p.y * c + p.x * s);
        }

        float falloff(float x) {
            return 1.0 / (1 + x * x);
        }

        float3 spectral(float t) {
            return 0.56 + 0.43 * cos(float3(1.0, 3.0, 4.65) + t * 6.2831853);
        }

        float segmentDistance(float2 p, float2 a, float2 b) {
            float2 d = b - a;
            return length(p - a - d * saturate(dot(p - a, d) / dot(d, d)));
        }

        struct Mark {
            float angle, gap, width;
        };

        // Intersect the union of three swept, chamfered forms. A slight convexity
        // across each stroke bends the reflection without softening its outline.
        float markDistance(float3 p, Mark mark) {
            float2 q = spin(p.xy, -mark.angle);
            float a = length(float2(q.x, max(abs(q.y) - 0.545, 0.0)));
            float b = segmentDistance(abs(p.xy) - float2(mark.gap, 0), float2(0.342, 0.296), float2(0.641, 0.0));
            float lateral = min(a - mark.width, b - 0.099);
            float h = 0.115 - 1.94 * square(max(0.0, lateral + 0.100));
            float2 d = float2(lateral, abs(p.z) - h);
            float r = min(0.010, mark.width * 0.48);
            float face = max((d.x + d.y + 0.034) * 0.707107,
                max((d.x + 0.33 * d.y + 0.006) * 0.949, (0.33 * d.x + d.y + 0.006) * 0.949));
            d += r;
            return max(face, min(max(d.x, d.y), 0.0) + length(max(d, 0.0)) - r);
        }

        float3 surfaceNormal(float3 p, Mark mark) {
            const float2 e = float2(0.0012, 0.0);
            return normalize(float3(markDistance(p + e.xyy, mark) - markDistance(p - e.xyy, mark),
                markDistance(p + e.yxy, mark) - markDistance(p - e.yxy, mark),
                markDistance(p + e.yyx, mark) - markDistance(p - e.yyx, mark)));
        }

        // Curved softbox and line sources in the crystal's reflection environment.
        float3 reflectedLight(float3 v, float3 p, float t) {
            v.xy = spin(v.xy, 0.52 - 0.08 * t);
            float u = v.y + 0.75 * p.y + 0.27 * p.x + 0.2 * sin(2.0 * t + 0.7);
            float w = v.x + 0.36 * p.x - 0.25 * t;
            float3 c = float3(0.004, 0.001, 0.025);
            c += float3(0.096, 0.065, 0.3) * gaussian((u - 0.62) * 2.5);
            c += float3(0.76, 0.86, 1.1) * (0.82 * gaussian((u - 0.65) * 6.9) + 4.8 * gaussian((u - 0.8) * 23.0));
            c += float3(0.91, 0.72, 0.98) * (0.72 * gaussian((u + 0.68) * 9.0) + 6.0 * gaussian((u + 0.48) * 36.0));
            c += float3(0.04, 0.42, 1.2) * (0.41 * falloff((u + 0.24) * 28.0) + 2.8 * gaussian((w + 0.83) * 26.0));
            c += float3(1.0, 0.32, 0.11) * gaussian((w - 0.77) * 19.0) * 2.5;
            c += float3(0.27, 0.33, 0.95) * gaussian((w + 0.62) * 9.0);
            c += float3(0.12, 0.012, 0.66) * gaussian((v.z - 0.14) * 7.0);
            c += float3(0.81, 0.9, 1.0) * gaussian((v.z + 0.42) * 26.0) * 2.0;
            return c;
        }

        // Step through the crystal to the exit face. At its critical angle use
        // the internally reflected ray, resolving the dispersion per channel.
        float3 transmitLight(float3 p, float3 rayDirection, float3 n, Mark mark, float t) {
            bool center = abs(p.x) < 0.267;
            float facing = saturate(-dot(n, rayDirection));
            float3 r = reflect(rayDirection, n);
            float3 refracted = refract(rayDirection, n, 0.658);
            float3 hit = p + refracted * 0.003;
            for (int i = 0; i < 12; ++i) {
                float d = -markDistance(hit, mark);
                hit += refracted * max(0.00005, d);
            }
            float3 exitNormal = -surfaceNormal(hit, mark);
            float3 exitRay = refract(refracted, exitNormal, 1.52);
            bool internal = length_squared(exitRay) < 0.1;
            float3 secondary = reflect(refracted, exitNormal);
            float3 v = internal ? secondary : exitRay;
            float3 reflected = reflectedLight(r, p, t);
            float3 dispersion = 0.045 * (exitNormal - n);
            float3 transmitted = float3(reflectedLight(v + dispersion, hit, t).r, reflectedLight(v, hit, t).g,
                reflectedLight(v - dispersion, hit, t).b);
            float3 dye = center ? float3(0.23, 0.032, 1.09) : float3(0.69, 0.74, 0.99);
            transmitted = (0.086 * reflectedLight(secondary, p, t) + transmitted) * dye;
            float fresnel = 0.096 + 0.75 * pow(1.0 - facing, 3.4);
            float3 c = mix(transmitted, reflected, fresnel);
            float strength = center ? 0.19 : 0.087;
            c += dye * (strength + 0.04 * sin(18.0 * p.y + 2.0 * t));
            c += reflected * (0.084 + gaussian((n.y - 0.5) * 7.0) * 0.44);
            c += spectral((n.x + n.y - 0.42 * p.y) + 0.7) * (1.0 - facing) * 0.15;
            c += float3(0.94, 0.88, 1.0) * square(1.0 - facing) * 0.51;
            return c;
        }

        float3 toneMap(float3 c) {
            c = max(c, 0.0);
            return pow(saturate((c * (2.51 * c + 0.03)) / (c * (2.43 * c + 0.59) + 0.14)), float3(1.0 / 2.2));
        }

        float3 render(float3 c, float2 p, float seconds, float caret, float modelHeightPx, float masking) {
            float t = seconds - seconds * seconds / 8.4;
            float arrival = smoothstep(0.40, 1.12, seconds);
            float scale = (0.69 + 0.31 * arrival + 0.049 * gaussian((seconds - 1.37) * 2.97)) * (1.0 - 0.6 * caret);
            Mark mark = {-0.272 * (1.0 - caret), 0.47 * (1.0 - arrival) + caret * 0.52, mix(0.096, 0.031, caret)};
            // Four rotated subpixel rays keep bright facets stable during the turn.
            // Limit supersampling to the mark's bounds. Test the central plane before
            // tracing the front surface and its internal reflection.
            float3 sum = 0;
            if (abs(p.x) < 1.38 && abs(p.y) < 0.86 && arrival > 0.0) {
                for (int sample = 0; sample < 4; ++sample) {
                    float2 grid = float2(0.125, 0.375);
                    if (sample > 1) grid = -grid;
                    if ((sample & 1) == 1) grid = float2(-grid.y, grid.x);
                    float3 rayOrigin = float3(0, 0, 4.4);
                    float3 rayDirection = normalize(float3(p + grid * 2.0 / modelHeightPx, -rayOrigin.z));
                    float yaw =
                        0.74 * gaussian((seconds - 0.61) * 2.28) - 0.24 + 0.342 * smoothstep(1.3, 4.2, seconds);
                    float pitch =
                        0.26 - 0.33 * gaussian((seconds - 0.76) * 2.35) - 0.17 * smoothstep(1.0, 4.2, seconds);
                    yaw *= 1.0 - caret;
                    pitch *= 1.0 - caret;
                    rayOrigin.xz = spin(rayOrigin.xz, yaw);
                    rayDirection.xz = spin(rayDirection.xz, yaw);
                    rayOrigin.yz = spin(rayOrigin.yz, pitch);
                    rayDirection.yz = spin(rayDirection.yz, pitch);
                    float3 surfacePlane = rayOrigin - rayDirection * (rayOrigin.z / rayDirection.z);

                    surfacePlane /= scale;
                    float3 h = surfacePlane - rayDirection * (0.123 / abs(rayDirection.z));

                    float3 filtered = c;
                    if (markDistance(surfacePlane, mark)
                        < 0.008 + 0.141 * length(rayDirection.xy) / abs(rayDirection.z)) {
                        float minDistance = 10.0;
                        for (int i = 0; i < 36; i++) {
                            float d = markDistance(h, mark);
                            minDistance = min(minDistance, d);
                            if (d < 0.00022 || h.z < -0.13) break;
                            h += rayDirection * d;
                        }
                        if (minDistance < 0.006) {
                            float3 n = surfaceNormal(h, mark);
                            float3 col = transmitLight(h, rayDirection, n, mark, t);
                            float alpha =
                                masking * arrival * (1.0 - smoothstep(0.00018, 1.08 / modelHeightPx, minDistance));
                            if (abs(h.x) > 0.27)
                                alpha *= 1.0 - smoothstep(0.0, 0.65, caret);
                            else
                                col = mix(col, float3(0.10, 0.039, 0.67), caret);
                            filtered = mix(c, toneMap(col), alpha);
                        }
                    }
                    sum += filtered;
                }
                c = sum * 0.25;
            }
            float burst = gaussian((seconds - 1.56) * 4.63);
            float2 e = p - float2(0.16, 0.62) * scale;
            float3 glare = burst * float3(0.45, 0.57, 0.98)
                           * (gaussian(e.y * 94.0) * falloff(e.x * 5.0) + 0.78 * falloff(length(e) * 10.0));
            glare += burst * float3(0.96, 0.67, 0.33) * 2.8 * falloff(length(e) * 49.0);
            return mix(c, float3(1.0), toneMap(glare) * 0.82 * masking * (1.0 - caret));
        }
        } // namespace Crystal
        } // namespace Aperture

        fragment float4 heroFragment(
            float4 position [[position]], constant float4& params [[buffer(0)]], constant float& dark [[buffer(1)]]) {
            using namespace Aperture;
            float2 p = (position.xy - params.xy * float2(0.5, 0.518)) * float2(1.0, -1.0) / params.y;
            float px = 1.0 / params.y;
            float t = clamp(params.z, 0.0, 4.2);
            float caret = smoothstep(0.0, 1.0, params.w);
            float time = t * (1.0 - t / 8.4);
            float travel = 1.0 - exp2(-1.4 * t);
            float show = ramp(0.105, 1.32, t);
            float form = ramp(0.28, 1.18, t);
            float pulse = gaussian((t - 1.44) * 1.94);
            float3 base = float3(mix(1.0, 30.0 / 255.0, dark));
            // Split the pane along the logo slash. Only the exposed area needs to
            // render the environment behind the refracting bevel.
            float cut = p.x - 0.28 * p.y;
            float edge = abs(cut) - 0.0028 - (1.0 - pow(1.0 - show, 2.2)) * 1.73;
            float3 c;
            if (caret >= 1.0) {
                c = base;
            } else if (edge < 0.0 && t > 0.108) {
                float bend = gaussian((edge + 0.011) * 32.0);
                float2 view = p + float2(sign(cut) * 0.043, 0.029 * cos(t * 3.0 - p.y * 5.0)) * bend;
                c = environment(view, time, travel, dark, form);
                c *= 1.0 - 0.42 * bend;
            } else {
                c = prism(p, edge, base, dark, show, t);
            }
            c += apertureLight(p, edge, dark, t);
            c *= 1.0 - (0.16 + 0.23 * dark) * form * gaussian(p.x * 2.4) * gaussian(p.y * 4.61);
            c += float3(0.36, 0.2, 1.0) * (0.16 + 0.12 * pulse) * gaussian(p.x * 5.0) * gaussian(p.y * 5.0);
            c = mix(c, base, caret);

            // Resolve the turning glass slash to a stationary, pixel-scaled caret.
            float2 center = p - float2(0.0, 0.026);
            if (t > 0.4 && caret < 0.992) {
                float mask = ramp(0.004, -0.02, edge);
                c = Crystal::render(
                    c, center * 2.44, t, caret, params.y / 1.22, mask * (1.0 - ramp(0.76, 0.992, caret)));
            }
            if (caret > 0.0) {
                float slant = 0.272 * (1.0 - caret);
                float2 stroke = Crystal::spin(center, slant);
                float d = length(float2(stroke.x, max(0.0, abs(stroke.y) - mix(0.22, 0.089, caret))));
                float strength = mix(caret, ramp(0.72, 0.99, caret), form);
                c = mix(c, float3(0.56, 0.36, 1.0), strength * ramp(0.0046 + 0.65 * px, 0.0046 - 0.65 * px, d));
            }

            // Let the aperture pass under the traffic lights without a white flash.
            // Keep this vignette anchored to the window corner at every render scale.
            float2 inset = position.xy / params.y - float2(0.162, 0.031);
            float corner = gaussian(inset.x * 1.87) * gaussian(inset.y * 4.64) * (1.0 - caret);
            float3 shade = saturate(c) * mix(float3(0.72, 0.75, 0.84), float3(0.36, 0.38, 0.48), dark);
            c = mix(c, saturate(c), ramp(0.02, 0.57, corner));
            c = mix(c, shade, corner);

            // Dither gradients lightly, keeping the seam and the final caret frame exact.
            float fade = ramp(-0.236, -0.472, p.y);
            c = mix(c, base, fade);
            c += (hash(position.xy) - 0.5) * (1.0 - fade) * (1.0 - caret) / 255.0;
            return float4(saturate(c), 1.0);
        }
        """#
}
