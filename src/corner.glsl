precision highp float;
uniform vec4 bounds; // center and half-size in framebuffer pixels
uniform float radius;

float distanceToEdge() {
    vec2 q = abs(gl_FragCoord.xy - bounds.xy) - bounds.zw + radius;
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - radius;
}
