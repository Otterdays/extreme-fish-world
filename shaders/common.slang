// common.slang — shared frame data, noise, ocean waves, sky and water medium (DESIGN §4.6–4.8).
// All colors are linear HDR; post.slang applies exposure, ACES and gamma.

struct FrameData {
    float4x4 viewProj;
    float4x4 invViewProj;
    float4x4 subModel;
    float4x4 subRot;
    float4 cameraPos;    // xyz pos, w = time
    float4 cameraFwd;    // xyz forward, w = underwater blend 0..1
    float4 sunDir;       // xyz direction TO sun
    float4 sunColor;     // rgb sun color, w = sun intensity
    float4 ocean;        // x = amplitude, y = choppiness, z = foam, w = time
    float4 ocean2;       // x = wind angle, y = detail scale, z = camera depth (m)
    float4 subForward;   // xyz sub forward, w = throttle
    float4 subParams;    // x = headlight intensity, y = prop angle, z = speed
    float4 viewport;     // xy = size px, zw = 1/size
    float4 misc;         // x = sim time, y = underwater blend, z = waterline, w = exposure
    float4 arena;        // x = radius m, y = top y, z = bottom y
    float4 water;        // x = reflection, y = sun glitter, z = ripple detail, w = wake
    float4 water2;       // x = turbidity, y = light shafts, z = caustics, w = swell
};

[[vk::binding(0, 0)]] ConstantBuffer<FrameData> frame;

static const float PI = 3.14159265359;

// ---------------------------------------------------------------- hashing & noise

float hash12(float2 p) {
    float3 p3 = frac(float3(p.xyx) * 0.1031);
    p3 += dot(p3, p3.yzx + 33.33);
    return frac((p3.x + p3.y) * p3.z);
}

float hash13(float3 p3) {
    p3 = frac(p3 * 0.1031);
    p3 += dot(p3, p3.zyx + 31.32);
    return frac((p3.x + p3.y) * p3.z);
}

float3 hash33(float3 p3) {
    p3 = frac(p3 * float3(0.1031, 0.1030, 0.0973));
    p3 += dot(p3, p3.yxz + 33.33);
    return frac((p3.xxy + p3.yxx) * p3.zyx);
}

float vnoise(float2 p) {
    float2 i = floor(p);
    float2 f = frac(p);
    float2 u = f * f * (3.0 - 2.0 * f);
    float a = hash12(i);
    float b = hash12(i + float2(1.0, 0.0));
    float c = hash12(i + float2(0.0, 1.0));
    float d = hash12(i + float2(1.0, 1.0));
    return lerp(lerp(a, b, u.x), lerp(c, d, u.x), u.y);
}

// Returns (value, d/dx, d/dy) of smooth value noise.
float3 vnoiseD(float2 p) {
    float2 i = floor(p);
    float2 f = frac(p);
    float2 u = f * f * (3.0 - 2.0 * f);
    float2 du = 6.0 * f * (1.0 - f);
    float a = hash12(i);
    float b = hash12(i + float2(1.0, 0.0));
    float c = hash12(i + float2(0.0, 1.0));
    float d = hash12(i + float2(1.0, 1.0));
    float k1 = b - a;
    float k2 = c - a;
    float k3 = a - b - c + d;
    float v = a + k1 * u.x + k2 * u.y + k3 * u.x * u.y;
    float2 g = float2(k1 + k3 * u.y, k2 + k3 * u.x) * du;
    return float3(v, g);
}

float fbm3(float2 p) {
    float s = 0.0;
    float a = 0.5;
    for (int i = 0; i < 3; i++) {
        s += a * vnoise(p);
        p = p * 2.03 + float2(17.1, 3.7);
        a *= 0.5;
    }
    return s;
}

float fbm4(float2 p) {
    float s = 0.0;
    float a = 0.5;
    for (int i = 0; i < 4; i++) {
        s += a * vnoise(p);
        p = p * 2.03 + float2(17.1, 3.7);
        a *= 0.5;
    }
    return s;
}

// ---------------------------------------------------------------- Gerstner ocean

// (direction angle rad, wavelength m, amplitude m, steepness)
static const float4 WAVES[6] = {
    float4( 0.55, 78.0, 0.86, 0.60),
    float4(-0.32, 44.0, 0.46, 0.58),
    float4( 1.22, 26.0, 0.26, 0.56),
    float4( 2.15, 15.5, 0.14, 0.52),
    float4(-1.05,  9.5, 0.075, 0.46),
    float4( 0.90,  6.2, 0.042, 0.40),
};

// Returns Gerstner displacement (xyz), gradient of height (out grad), crest steepness accumulator (out steep).
float3 gerstnerEval(float2 xz, float t, float amp, float windRot, out float2 grad, out float steepAcc) {
    float3 disp = float3(0.0, 0.0, 0.0);
    grad = float2(0.0, 0.0);
    steepAcc = 0.0;
    for (int i = 0; i < 6; i++) {
        float4 w = WAVES[i];
        float ang = w.x + windRot;
        float2 dir = float2(cos(ang), sin(ang));
        float k = 6.2831853 / w.y;
        float c = sqrt(9.81 / k);
        float A = w.z * amp;
        float f = k * (dot(dir, xz) - c * t);
        float sf = sin(f);
        float cf = cos(f);
        disp.xz += dir * (w.w * A * cf);
        disp.y += A * sf;
        grad += dir * (k * A * cf);
        steepAcc += w.w * k * A * saturate(sf + 0.35);
    }
    return disp;
}

// ---------------------------------------------------------------- sky

float3 skyColor(float3 dir, float3 sunDir) {
    dir = normalize(dir);
    float y = dir.y;
    float3 zenith = float3(0.040, 0.155, 0.450);
    float3 mid = float3(0.210, 0.450, 0.790);
    float3 horiz = float3(0.800, 0.730, 0.700);
    float t = saturate(y);
    float3 col = lerp(horiz, mid, pow(t, 0.55));
    col = lerp(col, zenith, pow(t, 1.9));
    float sd = saturate(dot(dir, sunDir));
    float low = pow(1.0 - saturate(abs(y)), 5.0);
    col = lerp(col, float3(1.22, 0.62, 0.33), low * pow(sd, 1.5) * 0.88);
    col += float3(1.05, 0.48, 0.19) * pow(sd, 6.0) * 0.55;
    col += float3(1.30, 0.72, 0.36) * pow(sd, 32.0) * 0.65;
    col += float3(1.65, 0.95, 0.52) * pow(sd, 380.0) * 1.9;
    if (y < 0.0) {
        float below = saturate(-y * 5.0);
        float3 under = lerp(float3(0.60, 0.64, 0.68), float3(1.02, 0.72, 0.50), pow(sd, 2.0) * 0.65);
        col = lerp(col, under, below);
    }
    return col;
}

// ---------------------------------------------------------------- water medium

float3 waterFogColor(float3 viewDir) {
    float3 deep = float3(0.006, 0.070, 0.100);
    float3 mid = float3(0.024, 0.190, 0.250);
    float up = saturate(viewDir.y * 0.5 + 0.5);
    return lerp(deep, mid, up);
}

float3 applyWater(float3 color, float3 worldPos, float3 camPos, float uw) {
    if (uw <= 0.001) return color;
    float dist = length(worldPos - camPos);
    float camDepth = saturate(-camPos.y / 120.0);
    float density = lerp(0.010, 0.018, camDepth);
    float fog = saturate(1.0 - exp(-dist * density));
    float3 vdir = normalize(worldPos - camPos);
    float3 fc = waterFogColor(vdir);
    fc += float3(0.035, 0.080, 0.075) * pow(saturate(dot(vdir, normalize(frame.sunDir.xyz)) * 0.5 + 0.5), 5.0);
    return lerp(color, fc, fog * uw);
}

float causticPattern(float2 p, float t) {
    float3 a = vnoiseD(p * 0.9 + float2(t * 0.18, t * 0.07));
    float3 b = vnoiseD(p * 1.7 - float2(t * 0.11, -t * 0.15) + a.yz * 0.9);
    float c = saturate(0.55 - abs(a.x * 0.6 + b.x * 0.5));
    return pow(c, 4.0) * 2.2;
}
