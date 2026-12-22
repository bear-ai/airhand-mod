#include <metal_stdlib>
using namespace metal;

struct Vertex {
    float4 position [[position]];
    float2 uv;
};

vertex Vertex videoVertex(uint id [[vertex_id]]) {
    float2 p = float2((id << 1) & 2, id & 2);
    return {float4(p.x * 2.0 - 1.0, 1.0 - p.y * 2.0, 0.0, 1.0), p};
}

// Catmull-Rom reconstruction of luma, bounded by the nearest samples.
float4 weights(float t) {
    float u = t*t, v = u*t;
    return float4(-0.5f*t+u-0.5f*v, 1.f-2.5f*u+1.5f*v,
                  0.5f*t+2.f*u-1.5f*v, 0.5f*(v-u));
}

float officeY(texture2d<float> tex, float2 uv, float4 crop, float2 mode) {
    float2 size = float2(tex.get_width(), tex.get_height());
    float2 p = uv*size - 0.5f;
    int2 lo = max(int2(0), int2(round(crop.xy*size)));
    int2 hi = min(int2(size), int2(round((crop.xy+crop.zw)*size))) - 1;
    float y, a, b, delta;
    if (mode.y > 0.f) {
        int2 origin = int2(floor(p));
        float4 wx = weights(fract(p.x)), wy = weights(fract(p.y));
        float4 rows;
        a = 1.f;
        b = 0.f;
        for (int j=0; j<4; ++j) {
            float4 row;
            for (int i=0; i<4; ++i)
                row[i] = tex.read(uint2(clamp(origin+int2(i-1,j-1),lo,hi))).r;
            rows[j] = dot(row,wx);
            if (j==1 || j==2) {
                a = min(a,min(row.y,row.z));
                b = max(b,max(row.y,row.z));
            }
        }
        y = clamp(dot(rows,wy),a,b);
        delta = y - (a+b)*0.5f;
    } else {
        int2 c = int2(round(p));
        y = tex.read(uint2(clamp(c,lo,hi))).r;
        float sum = 0.f;
        a = b = y;
        const int2 offsets[] = {int2(1,0),int2(-1,0),int2(0,1),int2(0,-1)};
        for (int i=0; i<4; ++i) {
            float n = tex.read(uint2(clamp(c+offsets[i],lo,hi))).r;
            sum += n;
            a = min(a,n);
            b = max(b,n);
        }
        delta = y - 0.25f*sum;
    }
    float gain = mode.x * smoothstep(0.025f,0.16f,b-a);
    return clamp(y + gain*clamp(0.18f*delta,-0.016f,0.016f),a,b);
}

// VideoToolbox 直接输出 NV12。按图像的 YCbCr 矩阵还原非线性 R'G'B'，不再做一次 gamma 转换。
fragment float4 videoFragment(Vertex v [[stage_in]],
                              texture2d<float> luma [[texture(0)]],
                              texture2d<float> chroma [[texture(1)]],
                              constant float4 &matrix [[buffer(0)]],
                              constant float4 &crop [[buffer(1)]],
                              constant float2 &office [[buffer(2)]]) {
    constexpr sampler linearClamp(coord::normalized, address::clamp_to_edge, filter::linear);
    float2 uv = crop.xy + v.uv * crop.zw;
    float black = matrix.z == 219.0 ? 16.0 : 0.0;
    float signal = office.x > 0.f ? officeY(luma, uv, crop, office) : luma.sample(linearClamp, uv).r;
    float y = (signal * 255.0 - black) / matrix.z;
    float2 cbcr = (chroma.sample(linearClamp, uv).rg * 255.0 - 128.0) / matrix.w;
    float kr = matrix.x, kb = matrix.y;
    float r = y + (2.0 - 2.0 * kr) * cbcr.y;
    float b = y + (2.0 - 2.0 * kb) * cbcr.x;
    float g = (y - kr * r - kb * b) / (1.0 - kr - kb);
    return float4(r, g, b, 1.0);
}
