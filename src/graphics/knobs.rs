const HIGHER_IS_LIGHTER: &[&str] = &["texture_quality", "max_lod"];

const LOW_MODE_SKIP: &[&str] = &["resolution_3d", "game_msaa", "max_lod"];

const MSAA: &[(i32, &str)] = &[(1, "Off"), (2, "2x"), (4, "4x"), (8, "8x")];
const MIP_LIMIT: &[(i32, &str)] = &[(0, "Full"), (1, "Half"), (2, "Quarter"), (3, "Eighth")];
const ANISO: &[(i32, &str)] = &[(0, "Off"), (1, "Per texture"), (2, "Forced on")];
const SKIN_WEIGHTS: &[(i32, &str)] = &[
    (1, "1 bone"),
    (2, "2 bones"),
    (4, "4 bones"),
    (255, "Unlimited"),
];
const SHADOW_RES: &[(i32, &str)] = &[
    (256, "256"),
    (512, "512"),
    (1024, "1024"),
    (2048, "2048"),
    (4096, "4096"),
];
const RAYCAST_BUDGET: &[(i32, &str)] = &[
    (0, "0"),
    (4, "4"),
    (16, "16"),
    (64, "64"),
    (256, "256"),
    (1024, "1024"),
    (4096, "4096"),
];

pub(crate) static KNOBS: &[Knob] = &[

    Knob {
        id: "urp_msaa",
        label: "MSAA (render pipeline)",
        hint: "Multisample anti-aliasing of the render pipeline. Off is the cheapest.",
        group: Group::AntiAliasing,
        control: Control::Choice(MSAA),
        source: Source::Urp("msaaSampleCount"),
        default: Value::Int(1),
    },
    Knob {
        id: "game_msaa",
        label: "MSAA (game 3D buffer)",
        hint: "The game's own MSAA switch for its 3D render texture.",
        group: Group::AntiAliasing,
        control: Control::Toggle,
        source: Source::GameMsaa,
        default: Value::Bool(false),
    },

    Knob {
        id: "resolution_3d",
        label: "3D resolution scale",
        hint: "Size of the 3D scene buffer. The UI stays sharp. The game itself uses 0.7 to 1.0.",
        group: Group::Resolution,
        control: Control::Slider {
            min: 0.3,
            max: 1.0,
            step: 0.05,
        },
        source: Source::GameResolution,
        default: Value::Float(1.0),
    },
    Knob {
        id: "urp_render_scale",
        label: "Pipeline render scale",
        hint: "Render scale of the render pipeline. Can also blur UI that the pipeline draws.",
        group: Group::Resolution,
        control: Control::Slider {
            min: 0.3,
            max: 1.0,
            step: 0.05,
        },
        source: Source::Urp("renderScale"),
        default: Value::Float(1.0),
    },

    Knob {
        id: "texture_quality",
        label: "Texture resolution",
        hint: "Skips the largest mip levels of every texture. Lowers VRAM use.",
        group: Group::Textures,
        control: Control::Choice(MIP_LIMIT),
        source: Source::Quality("globalTextureMipmapLimit"),
        default: Value::Int(0),
    },
    Knob {
        id: "anisotropic",
        label: "Anisotropic filtering",
        hint: "Sharper textures at grazing angles. Off is the cheapest.",
        group: Group::Textures,
        control: Control::Choice(ANISO),
        source: Source::Quality("anisotropicFiltering"),
        default: Value::Int(1),
    },

    Knob {
        id: "lod_bias",
        label: "LOD bias",
        hint: "Lower values switch to simpler models sooner.",
        group: Group::Models,
        control: Control::Slider {
            min: 0.1,
            max: 2.0,
            step: 0.05,
        },
        source: Source::Quality("lodBias"),
        default: Value::Float(1.0),
    },
    Knob {
        id: "max_lod",
        label: "Skip detailed LODs",
        hint: "Maximum LOD level: 0 keeps every level, higher values drop the most detailed ones.",
        group: Group::Models,
        control: Control::IntSlider { min: 0, max: 3 },
        source: Source::Quality("maximumLODLevel"),
        default: Value::Int(0),
    },
    Knob {
        id: "skin_weights",
        label: "Skin weights",
        hint: "Bones that move each vertex of animated models.",
        group: Group::Models,
        control: Control::Choice(SKIN_WEIGHTS),
        source: Source::Quality("skinWeights"),
        default: Value::Int(4),
    },

    Knob {
        id: "main_shadows",
        label: "Main light shadows",
        hint: "Shadows from the sun / main light.",
        group: Group::Shadows,
        control: Control::Toggle,
        source: Source::Urp("supportsMainLightShadows"),
        default: Value::Bool(true),
    },
    Knob {
        id: "shadow_distance",
        label: "Shadow distance",
        hint: "Shadows are drawn up to this distance from the camera.",
        group: Group::Shadows,
        control: Control::Slider {
            min: 0.0,
            max: 200.0,
            step: 5.0,
        },
        source: Source::Urp("shadowDistance"),
        default: Value::Float(50.0),
    },
    Knob {
        id: "shadow_resolution",
        label: "Shadow map resolution",
        hint: "Resolution of the main light shadow map.",
        group: Group::Shadows,
        control: Control::Choice(SHADOW_RES),
        source: Source::Urp("mainLightShadowmapResolution"),
        default: Value::Int(2048),
    },
    Knob {
        id: "shadow_cascades",
        label: "Shadow cascades",
        hint: "More cascades look better far away and cost more.",
        group: Group::Shadows,
        control: Control::IntSlider { min: 1, max: 4 },
        source: Source::Urp("shadowCascadeCount"),
        default: Value::Int(1),
    },
    Knob {
        id: "soft_shadows",
        label: "Soft shadows",
        hint: "Filtered shadow edges.",
        group: Group::Shadows,
        control: Control::Toggle,
        source: Source::Urp("supportsSoftShadows"),
        default: Value::Bool(false),
    },
    Knob {
        id: "additional_shadows",
        label: "Additional light shadows",
        hint: "Shadows from point and spot lights.",
        group: Group::Shadows,
        control: Control::Toggle,
        source: Source::Urp("supportsAdditionalLightShadows"),
        default: Value::Bool(false),
    },

    Knob {
        id: "additional_lights",
        label: "Additional lights",
        hint: "Point and spot lights per object.",
        group: Group::Lighting,
        control: Control::IntSlider { min: 0, max: 8 },
        source: Source::Urp("maxAdditionalLightsCount"),
        default: Value::Int(4),
    },
    Knob {
        id: "hdr",
        label: "HDR",
        hint: "High dynamic range buffer. Off saves memory and bandwidth.",
        group: Group::Lighting,
        control: Control::Toggle,
        source: Source::Urp("supportsHDR"),
        default: Value::Bool(true),
    },

    flag("fx_bloom", "Bloom", "IsBloom", "Glow around bright areas."),
    flag(
        "fx_dof",
        "Depth of field",
        "IsDOF",
        "Blur of out-of-focus areas.",
    ),
    flag(
        "fx_diffusion",
        "Diffusion",
        "IsDiffution",
        "Soft glow filter.",
    ),
    flag(
        "fx_sun_shaft",
        "Sun shafts",
        "IsSunShaft",
        "Screen-space light shafts from the sun.",
    ),
    flag(
        "fx_indirect_light_shaft",
        "Indirect light shafts",
        "IsIndirectLightShaft",
        "Screen-space indirect light shafts.",
    ),
    flag(
        "fx_global_fog",
        "Global fog",
        "IsGlobalFog",
        "Distance fog.",
    ),
    flag(
        "fx_tilt_shift",
        "Tilt shift",
        "IsTiltShift",
        "Miniature-style blur.",
    ),
    flag(
        "fx_radial_blur",
        "Radial blur",
        "IsRadialBlur",
        "Speed blur from the center.",
    ),
    flag(
        "fx_lens_distortion",
        "Lens distortion",
        "IsLensDistortion",
        "Lens bending effect.",
    ),
    flag(
        "fx_chromatic_aberration",
        "Chromatic aberration",
        "IsChromaticAberration",
        "Color fringes at the edges.",
    ),
    flag(
        "fx_fluctuation",
        "Fluctuation",
        "IsFluctuation",
        "Heat-haze style wobble.",
    ),
    flag(
        "fx_screen_overlay",
        "Screen overlay",
        "IsScreenOverlay",
        "Full-screen overlay layer.",
    ),
    flag(
        "fx_color_correction",
        "Color correction",
        "IsColorCorrection",
        "Color correction pass.",
    ),
    flag(
        "fx_color_grading",
        "Color grading",
        "IsColorGrading",
        "Color grading pass.",
    ),
    flag(
        "fx_tone_curve",
        "Tone curve",
        "IsToneCurve",
        "Tone curve pass.",
    ),
    flag(
        "fx_exposure",
        "Exposure",
        "IsExposure",
        "Exposure adjustment pass.",
    ),

    Knob {
        id: "particle_raycast_budget",
        label: "Particle collision budget",
        hint: "Raycasts per frame for particle collisions.",
        group: Group::Particles,
        control: Control::Choice(RAYCAST_BUDGET),
        source: Source::Quality("particleRaycastBudget"),
        default: Value::Int(256),
    },
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Value {
    Bool(bool),
    Int(i32),
    Float(f32),
}

impl Value {
    pub(crate) fn same(self, other: Value) -> bool {
        match (self, other) {
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Int(a), Value::Int(b)) => a == b,
            (Value::Float(a), Value::Float(b)) => (a - b).abs() < 0.001,
            _ => false,
        }
    }

    pub(crate) fn to_json(self) -> serde_json::Value {
        match self {
            Value::Bool(b) => serde_json::Value::Bool(b),
            Value::Int(i) => serde_json::Value::from(i),

            Value::Float(f) => serde_json::Value::from((f as f64 * 1000.0).round() / 1000.0),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Bool,
    Int,
    Float,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Control {
    Toggle,
    Slider { min: f32, max: f32, step: f32 },
    IntSlider { min: i32, max: i32 },
    Choice(&'static [(i32, &'static str)]),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    Quality(&'static str),

    Urp(&'static str),

    GameFlag(&'static str),

    GameResolution,

    GameMsaa,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Group {
    AntiAliasing,
    Resolution,
    Textures,
    Models,
    Shadows,
    Lighting,
    PostEffects,
    Particles,
}

impl Group {
    pub(crate) const ALL: [Group; 8] = [
        Group::AntiAliasing,
        Group::Resolution,
        Group::Textures,
        Group::Models,
        Group::Shadows,
        Group::Lighting,
        Group::PostEffects,
        Group::Particles,
    ];

    pub(crate) fn title(self) -> &'static str {
        match self {
            Group::AntiAliasing => "Anti-aliasing",
            Group::Resolution => "Resolution",
            Group::Textures => "Textures",
            Group::Models => "Models",
            Group::Shadows => "Shadows",
            Group::Lighting => "Lighting",
            Group::PostEffects => "Post effects",
            Group::Particles => "Particles",
        }
    }
}

pub(crate) struct Knob {
    pub(crate) id: &'static str,
    pub(crate) label: &'static str,
    pub(crate) hint: &'static str,
    pub(crate) group: Group,
    pub(crate) control: Control,
    pub(crate) source: Source,

    pub(crate) default: Value,
}

impl Knob {
    fn exists_in(&self, android: bool) -> bool {
        !(android && matches!(self.source, Source::Quality(_)))
    }

    pub(crate) fn exists(&self) -> bool {
        self.exists_in(cfg!(target_os = "android"))
    }

    pub(crate) fn kind(&self) -> Kind {
        match self.control {
            Control::Toggle => Kind::Bool,
            Control::Slider { .. } => Kind::Float,
            Control::IntSlider { .. } | Control::Choice(_) => Kind::Int,
        }
    }

    pub(crate) fn accepts(&self, value: Value) -> bool {
        match (self.control, value) {
            (Control::Toggle, Value::Bool(_)) => true,
            (Control::Slider { min, max, .. }, Value::Float(f)) => {
                f.is_finite() && f >= min && f <= max
            }
            (Control::IntSlider { min, max }, Value::Int(i)) => i >= min && i <= max,
            (Control::Choice(options), Value::Int(i)) => options.iter().any(|(v, _)| *v == i),
            _ => false,
        }
    }

    pub(crate) fn parse(&self, json: &serde_json::Value) -> Option<Value> {
        let value = match self.kind() {
            Kind::Bool => Value::Bool(json.as_bool()?),
            Kind::Int => Value::Int(i32::try_from(json.as_i64()?).ok()?),
            Kind::Float => Value::Float(json.as_f64()? as f32),
        };
        self.accepts(value).then_some(value)
    }

    pub(crate) fn lowered_when_unfocused(&self) -> bool {
        !LOW_MODE_SKIP.contains(&self.id)
    }

    pub(crate) fn lowest(&self) -> Value {
        let high = HIGHER_IS_LIGHTER.contains(&self.id);
        match self.control {
            Control::Toggle => Value::Bool(false),
            Control::Slider { min, max, .. } => Value::Float(if high { max } else { min }),
            Control::IntSlider { min, max } => Value::Int(if high { max } else { min }),
            Control::Choice(options) => {
                let values = options.iter().map(|(v, _)| *v);
                Value::Int(if high { values.max() } else { values.min() }.unwrap_or(0))
            }
        }
    }

    pub(crate) fn display(&self, value: Value) -> String {
        match (self.control, value) {
            (Control::Choice(options), Value::Int(i)) => options
                .iter()
                .find(|(v, _)| *v == i)
                .map_or_else(|| i.to_string(), |(_, label)| (*label).to_owned()),
            (_, Value::Bool(b)) => if b { "On" } else { "Off" }.to_owned(),
            (_, Value::Int(i)) => i.to_string(),
            (_, Value::Float(f)) => format!("{f:.2}"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Step {
    Nothing,

    Write {
        value: Value,
        capture: bool,
    },

    Restore(Value),
}

const fn flag(
    id: &'static str,
    label: &'static str,
    field: &'static str,
    hint: &'static str,
) -> Knob {
    Knob {
        id,
        label,
        hint,
        group: Group::PostEffects,
        control: Control::Toggle,
        source: Source::GameFlag(field),
        default: Value::Bool(false),
    }
}

pub(crate) fn by_id(id: &str) -> Option<&'static Knob> {
    KNOBS.iter().find(|k| k.id == id)
}

pub(crate) fn plan(current: Value, wanted: Option<Value>, original: Option<Value>) -> Step {
    match wanted {
        Some(want) if current.same(want) => Step::Nothing,
        Some(want) => Step::Write {
            value: want,
            capture: original.is_none(),
        },
        None => match original {
            Some(orig) if !current.same(orig) => Step::Restore(orig),
            _ => Step::Nothing,
        },
    }
}

#[cfg(test)]
mod tests;
