#ifndef LIGHTSIM_VEC4_HPP
#define LIGHTSIM_VEC4_HPP

// Four packed floats, using the GCC/Clang vector extension. Arithmetic operators work per component,
// scalar float operands are broadcast, and components are read with v[i].
typedef float vec4 __attribute__((vector_size(16)));

static inline vec4 vec4_replicate(float x) {
    return vec4 {x, x, x, x};
}

static inline vec4 vec4_abs(vec4 v) {
    return v < 0.0f ? -v : v;
}

// per component min(v, limit)
static inline vec4 vec4_min(vec4 v, float limit) {
    return (v + limit - vec4_abs(v - limit)) / 2.0f;
}

#endif /* LIGHTSIM_VEC4_HPP */
