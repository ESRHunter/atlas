use crate::{tiling::Layout, Atlas};
use smithay::{
    backend::renderer::{
        element::{surface::WaylandSurfaceRenderElement, Element, Id, Kind, RenderElement, Wrap},
        gles::{
            element::PixelShaderElement, GlesError, GlesFrame, GlesPixelProgram, GlesRenderer,
            GlesTexProgram, Uniform, UniformName, UniformType,
        },
        utils::CommitCounter,
    },
    desktop::utils::with_surfaces_surface_tree,
    output::Output,
    utils::{Buffer, Physical, Rectangle, Scale, Transform},
    wayland::seat::WaylandFocus,
};
use std::collections::HashMap;

type Area = Rectangle<i32, Physical>;
type Surface = Wrap<WaylandSurfaceRenderElement<GlesRenderer>>;

struct Programs {
    mask: GlesTexProgram,
    outline: GlesPixelProgram,
}

fn programs(renderer: &mut GlesRenderer) -> Result<Programs, GlesError> {
    let shape = [
        UniformName::new("bounds", UniformType::_4f),
        UniformName::new("radius", UniformType::_1f),
    ];
    let mask = renderer.compile_custom_texture_shader(
        concat!(
            "#version 100\n//_DEFINES_\n",
            "#ifdef EXTERNAL\n#extension GL_OES_EGL_image_external : require\n#endif\n",
            include_str!("corner.glsl"),
            r#"
#ifdef EXTERNAL
uniform samplerExternalOES tex;
#else
uniform sampler2D tex;
#endif
uniform float alpha;
varying vec2 v_coords;
void main() {
    vec4 color = texture2D(tex, v_coords);
#ifdef NO_ALPHA
    color.a = 1.0;
#endif
    gl_FragColor = color * (alpha * clamp(0.5 - distanceToEdge(), 0.0, 1.0));
}
"#
        ),
        &shape,
    )?;
    let outline = renderer.compile_custom_pixel_shader(
        concat!(
            include_str!("corner.glsl"),
            r#"
uniform vec4 accent;
uniform float thickness;
void main() {
    float d = distanceToEdge();
    gl_FragColor = accent * clamp(0.5 + min(d, thickness - d), 0.0, 1.0);
}
"#
        ),
        &[
            shape[0].clone(),
            shape[1].clone(),
            UniformName::new("accent", UniformType::_4f),
            UniformName::new("thickness", UniformType::_1f),
        ],
    )?;
    Ok(Programs { mask, outline })
}

#[derive(Clone, Debug)]
struct Corners {
    bounds: [f32; 4],
    radius: f32,
}

impl Corners {
    fn uniforms(&self) -> Vec<Uniform<'static>> {
        vec![
            Uniform::new("bounds", self.bounds),
            Uniform::new("radius", self.radius),
        ]
    }
}

#[derive(Default)]
pub struct Tiles {
    surfaces: HashMap<Id, Corners>,
    mask: Option<GlesTexProgram>,
    pub border: Option<PixelShaderElement>,
}

impl Tiles {
    pub fn new(state: &Atlas, renderer: &mut GlesRenderer, output: &Output) -> Self {
        let mut tiles = Self::default();
        if state.layout() != Layout::Tile || state.config.tile_radius == 0 {
            return tiles;
        }
        // Each EGL context owns its shader programs. Cache failures too.
        let context = renderer.egl_context().user_data();
        if context.get::<Option<Programs>>().is_none() {
            let compiled = programs(renderer)
                .map_err(|e| eprintln!("Скругление окон: {e}"))
                .ok();
            renderer
                .egl_context()
                .user_data()
                .insert_if_missing(|| compiled);
        }
        let Some(Some(shaders)) = renderer.egl_context().user_data().get::<Option<Programs>>()
        else {
            return tiles;
        };
        let scale = output.current_scale().fractional_scale();
        let Some(view) = state.space.output_geometry(output) else {
            return tiles;
        };
        let transform = output.current_transform().invert();
        let Some(mode) = output.current_mode() else {
            return tiles;
        };
        let size = transform.transform_size(mode.size);
        let focused = state.focused_window();
        for window in state.space.elements() {
            if !state.tiled(window) || state.mode(window).sized() {
                continue;
            }
            let Some(root) = window.wl_surface() else {
                continue;
            };
            let Some(mut rect) = state.space.element_geometry(window) else {
                continue;
            };
            if rect.is_empty() || !rect.overlaps(view) {
                continue;
            }
            rect.loc -= view.loc;
            let physical = rect.to_physical_precise_round(scale);
            // Apply the same output transform as the damage tracker.
            let r = transform.transform_rect_in(physical, &size);
            let half_w = r.size.w as f32 * 0.5;
            let half_h = r.size.h as f32 * 0.5;
            let corners = Corners {
                bounds: [
                    r.loc.x as f32 + half_w,
                    r.loc.y as f32 + half_h,
                    half_w,
                    half_h,
                ],
                radius: (state.config.tile_radius as f32 * scale as f32)
                    .min(half_w)
                    .min(half_h),
            };
            // Include client decorations and subsurfaces, leaving popups independent.
            with_surfaces_surface_tree(&root, |s, _| {
                tiles.surfaces.insert(Id::from(s), corners.clone());
            });
            if focused.as_ref() == Some(window) && state.config.border > 0 {
                let t = state.config.border;
                let padding = (t as f64 / scale).ceil() as i32;
                rect.loc -= (padding, padding).into();
                rect.size.w += 2 * padding;
                rect.size.h += 2 * padding;
                let mut uniforms = corners.uniforms();
                uniforms.push(Uniform::new("accent", state.config.accent));
                uniforms.push(Uniform::new("thickness", t as f32));
                tiles.border = Some(PixelShaderElement::new(
                    shaders.outline.clone(),
                    rect,
                    None,
                    1.,
                    uniforms,
                    Kind::Unspecified,
                ));
            }
        }
        tiles.mask = Some(shaders.mask.clone());
        tiles
    }

    pub fn wrap(&self, inner: Surface) -> crate::panel::Overlay {
        let (Some(corners), Some(program)) = (self.surfaces.get(inner.id()), &self.mask) else {
            return crate::panel::Overlay::Window(inner);
        };
        crate::panel::Overlay::Rounded(Rounded {
            inner,
            program: program.clone(),
            corners: corners.clone(),
        })
    }
}

#[derive(Debug)]
pub struct Rounded {
    inner: Surface,
    program: GlesTexProgram,
    corners: Corners,
}

impl Element for Rounded {
    fn id(&self) -> &Id {
        self.inner.id()
    }
    fn current_commit(&self) -> CommitCounter {
        self.inner.current_commit()
    }
    fn src(&self) -> Rectangle<f64, Buffer> {
        self.inner.src()
    }
    fn transform(&self) -> Transform {
        self.inner.transform()
    }
    fn geometry(&self, scale: Scale<f64>) -> Area {
        self.inner.geometry(scale)
    }
    fn alpha(&self) -> f32 {
        self.inner.alpha()
    }
    // The default empty opaque region lets the background show through the corners.
}

impl RenderElement<GlesRenderer> for Rounded {
    fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        src: Rectangle<f64, Buffer>,
        dst: Area,
        damage: &[Area],
        _: &[Area],
    ) -> Result<(), GlesError> {
        frame.override_default_tex_program(self.program.clone(), self.corners.uniforms());
        let result = RenderElement::<GlesRenderer>::draw(&self.inner, frame, src, dst, damage, &[]);
        frame.clear_tex_program_override();
        result
    }
}
