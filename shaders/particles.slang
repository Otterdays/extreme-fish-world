// particles.slang — GPU-driven marine snow + propeller bubbles, no vertex buffers (DESIGN §4.15).

#include "common.slang"

struct ParticleVSOut {
    float4 pos : SV_Position;
    float2 uv : TEXCOORD0;
    float3 color : TEXCOORD1;
    float alpha : TEXCOORD2;
    float kind : TEXCOORD3;
};

static const uint MARINE_COUNT = 2200;
static const uint BUBBLE_COUNT = 360;

[shader("vertex")]
ParticleVSOut particleVS(uint vid : SV_VertexID, uint iid : SV_InstanceID) {
    ParticleVSOut o;
    float2 corner = float2(
        (vid == 1 || vid == 3 || vid == 4) ? 1.0 : -1.0,
        (vid == 2 || vid == 4 || vid == 5) ? 1.0 : -1.0);
    o.uv = corner * 0.5 + 0.5;

    float3 cam = frame.cameraPos.xyz;
    float3 camF = normalize(frame.cameraFwd.xyz);
    float3 right = normalize(cross(camF, float3(0.0, 1.0, 0.0)));
    float3 up = cross(right, camF);
    float t = frame.misc.x;
    float uw = saturate(frame.misc.y);

    float3 worldPos = float3(0.0, 0.0, 0.0);
    float size = 0.02;
    float3 col = float3(1.0, 1.0, 1.0);
    float alpha = 1.0;
    float kind = 0.0;

    if (iid < MARINE_COUNT) {
        // Marine snow: world-anchored tile wrapped around the camera.
        float3 rnd = hash33(float3(float(iid) * 1.37, 7.1, 3.3));
        float3 box = float3(64.0, 36.0, 64.0);
        float3 anchor = rnd * box;
        anchor.x += sin(t * 0.22 + rnd.y * 12.0) * 0.9;
        anchor.z += cos(t * 0.17 + rnd.z * 9.0) * 0.9;
        anchor.y -= t * (0.12 + rnd.x * 0.28);
        float3 rel = anchor - cam;
        rel = rel - box * round(rel / box);
        worldPos = cam + rel;
        float dist = length(rel);
        float r = rnd.z;
        size = max(0.014 + r * 0.030, dist * 0.00135);
        float twinkle = 0.55 + 0.45 * sin(t * (0.8 + rnd.x * 1.6) + rnd.y * 40.0);
        col = lerp(float3(0.70, 0.92, 0.95), float3(1.0, 0.93, 0.78), rnd.x) * 0.9;
        float fadeDist = saturate(1.0 - dist / 34.0);
        alpha = fadeDist * fadeDist * twinkle * uw * 0.70 * exp(-dist * 0.010);
        kind = 0.0;
    } else {
        // Propeller bubbles rising in the sub's wake.
        float idx = float(iid - MARINE_COUNT);
        float3 rnd = hash33(float3(idx * 0.731 + 3.1, 11.7, 5.9));
        float3 subPos = mul(frame.subModel, float4(0.0, 0.0, 0.0, 1.0)).xyz;
        float3 subFwd = normalize(frame.subForward.xyz);
        float3 propPos = subPos - subFwd * 4.05;
        float cycle = frac(t * (0.52 + rnd.x * 0.38) + rnd.y * 7.0);
        float3 off = float3((rnd.x - 0.5) * 0.55, (rnd.z - 0.5) * 0.45, (rnd.y - 0.5) * 0.55);
        float3 pos = propPos + off;
        pos -= subFwd * (cycle * (0.7 + 0.10 * abs(frame.subParams.z)));
        pos.y += cycle * cycle * (1.7 + rnd.z * 2.6);
        pos.x += sin(t * 3.1 + rnd.x * 19.0 + cycle * 6.0) * 0.10 * cycle;
        pos.z += cos(t * 2.7 + rnd.z * 17.0 + cycle * 5.0) * 0.10 * cycle;
        worldPos = pos;
        float dist = length(cam - pos);
        size = (0.030 + rnd.z * 0.070) * (0.55 + cycle * 0.85);
        float act = saturate(0.22 + abs(frame.subForward.w) * 1.2);
        alpha = pow(saturate(1.0 - cycle), 1.15) * 0.62 * act * exp(-dist * 0.010);
        alpha *= smoothstep(0.7, -0.3, pos.y);
        col = float3(0.85, 0.96, 1.0);
        kind = 1.0;
    }

    float3 offset = right * (corner.x * size) + up * (corner.y * size);
    o.pos = mul(frame.viewProj, float4(worldPos + offset, 1.0));
    o.color = col;
    o.alpha = saturate(alpha);
    o.kind = kind;
    return o;
}

struct ParticleFSIn {
    float4 pos : SV_Position;
    float2 uv : TEXCOORD0;
    float3 color : TEXCOORD1;
    float alpha : TEXCOORD2;
    float kind : TEXCOORD3;
};

[shader("fragment")]
float4 particleFS(ParticleFSIn inp) : SV_Target {
    float2 c = inp.uv * 2.0 - 1.0;
    float r = length(c);
    float a;
    if (inp.kind > 0.5) {
        float ring = smoothstep(0.96, 0.76, r) * smoothstep(0.48, 0.72, r);
        float hi = smoothstep(0.34, 0.0, length(c - float2(-0.32, -0.32)));
        a = (ring * 0.95 + hi * 0.60 + 0.045) * smoothstep(1.0, 0.90, r);
    } else {
        a = smoothstep(1.0, 0.0, r);
        a *= a;
    }
    float alpha = a * inp.alpha;
    return float4(inp.color * alpha, 0.0);
}
