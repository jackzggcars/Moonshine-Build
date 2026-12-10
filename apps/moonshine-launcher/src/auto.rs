//! Auto settings: performance choices for the PC the launcher runs on,
//! from its processor, memory, graphics card and screen (`specs.rs`).
//!
//! The rules follow `docs/launchers/6-Play-SeriesS-30fps.bat`, the setup
//! measured steadiest on an 8 GB card, 16 GB, 6-core PC: the Series S
//! profile, a 30 fps cap, upscaling at half size, Reflex on, no generated
//! frames. Bigger cards step up to Series X and a larger render size;
//! smaller ones render smaller and output at 1080p. Controls are never
//! touched.

use serde::Serialize;

use crate::config::Config;

pub const VENDOR_NVIDIA: u32 = 0x10DE;
pub const VENDOR_AMD: u32 = 0x1002;
pub const VENDOR_INTEL: u32 = 0x8086;

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Gpu {
    pub name: String,
    pub vendor: u32,
    /// Dedicated video memory, MB.
    pub vram_mb: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Specs {
    pub cpu: String,
    pub cores: u32,
    pub threads: u32,
    /// Installed memory, MB.
    pub ram_mb: u64,
    /// The card with the most dedicated memory.
    pub gpu: Option<Gpu>,
    /// The main screen, pixels.
    pub screen: Option<(u32, u32)>,
}

/// The settings `recommend` chose and one line on each, for the page.
#[derive(Clone, Debug, Serialize)]
pub struct Recommendation {
    pub config: Config,
    pub tier: &'static str,
    pub reasons: Vec<String>,
}

/// `base` with the performance choices for `specs`.
pub fn recommend(specs: &Specs, base: &Config) -> Recommendation {
    let mut c = base.clone();
    let mut why = Vec::new();
    let vendor = specs.gpu.as_ref().map_or(0, |g| g.vendor);
    let vram = specs.gpu.as_ref().map_or(0, |g| g.vram_mb);
    let nvidia = vendor == VENDOR_NVIDIA;

    // How much the card can carry decides the console profile and the render size.
    let tier = if vram == 0 {
        "unknown card"
    } else if vram < 7_000 {
        "entry"
    } else if vram < 11_000 {
        "mid"
    } else if vram < 15_000 {
        "high"
    } else {
        "top"
    };
    let strong_cpu = specs.threads >= 12 && specs.ram_mb >= 15_000;
    let series_x = matches!(tier, "top") || (tier == "high" && strong_cpu);
    c.console = if series_x { "series-x" } else { "series-s" }.into();
    why.push(if series_x {
        format!("Series X profile: {} of video memory and {} threads carry its larger textures.", gb(vram), specs.threads)
    } else if vram > 0 {
        format!("Series S profile: it needs less video memory and processor time than Series X ({} card).", gb(vram))
    } else {
        "Series S profile: the graphics card could not be read, so the lighter profile.".into()
    });

    c.frame_rate = "30".into();
    why.push("30 fps cap: the rate Moonshine holds steadiest; a steady 30 feels smoother than a 40 that dips.".into());

    c.upscaler = match vendor {
        VENDOR_NVIDIA => "dlss",
        VENDOR_AMD | VENDOR_INTEL => "fsr",
        _ => crate::config::DEFAULT,
    }
    .into();
    c.upscaler_scale = match tier {
        "entry" => "ultra performance",
        "high" => "balanced",
        "top" => "quality",
        _ => "performance",
    }
    .into();
    if c.upscaler != crate::config::DEFAULT {
        why.push(format!(
            "{} at {}: rendering smaller and upscaling is the largest single cut in graphics time.",
            c.upscaler.to_uppercase(),
            c.upscaler_scale
        ));
    }

    c.frame_generation = "off".into();
    why.push(
        "Frame generation off: generated frames cost graphics time the real frames need.".into(),
    );

    c.reflex = if nvidia { "on" } else { "off" }.into();
    if nvidia {
        why.push("Reflex on: fewer frames queued, so steadier pacing and less input lag.".into());
    }

    // Output size: the screen's, capped by what the card carries.
    let cap = match tier {
        "entry" | "unknown card" => 1080,
        "mid" => 1440,
        _ => 2160,
    };
    c.resolution = match specs.screen.map(|(_, h)| h.min(cap)) {
        Some(h) if h >= 2160 => "4k",
        Some(h) if h >= 1440 => "1440p",
        Some(h) if h >= 1080 => "1080p",
        Some(_) => "720p",
        None => crate::config::DEFAULT,
    }
    .into();
    if let Some((w, h)) = specs.screen {
        why.push(format!(
            "Output {}: your screen is {w} x {h}{}.",
            c.resolution,
            if h > cap {
                ", capped for the card's memory"
            } else {
                ""
            }
        ));
    }

    c.preload_threads = if specs.ram_mb > 0 && specs.ram_mb < 12_000 {
        "low"
    } else {
        "high"
    }
    .into();
    why.push(if c.preload_threads == "high" {
        "Shader compile threads high while the menu holds; Moonshine drops back in play so the game keeps the processor.".into()
    } else {
        "Shader compile threads low: under 12 GB of memory, more workers would page.".into()
    });

    c.display_mode = "borderless".into();
    c.async_submit = crate::config::DEFAULT.into();
    c.perf_overlay = "mini".into();
    c.card_budget_mb = 0;
    why.push("Small frame-time panel on (F9 hides it), so a dip below 30 shows at once.".into());
    c.auto_applied = true;
    Recommendation {
        config: c,
        tier,
        reasons: why,
    }
}

fn gb(mb: u64) -> String {
    format!("{:.0} GB", mb as f64 / 1024.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pc(vendor: u32, vram_mb: u64, threads: u32, ram_mb: u64, screen: (u32, u32)) -> Specs {
        Specs {
            cpu: "cpu".into(),
            cores: threads / 2,
            threads,
            ram_mb,
            gpu: Some(Gpu {
                name: "card".into(),
                vendor,
                vram_mb,
            }),
            screen: Some(screen),
        }
    }

    #[test]
    fn an_8gb_nvidia_card_gets_the_thirty_fps_launcher_setup() {
        // RTX 3070 Ti (8 GB), i5-12400F (12 threads), 16 GB, 1440p screen.
        let r = recommend(
            &pc(VENDOR_NVIDIA, 8_000, 12, 16_200, (2560, 1440)),
            &Config::default(),
        );
        let c = &r.config;
        assert_eq!(r.tier, "mid");
        assert_eq!(c.console, "series-s");
        assert_eq!(c.frame_rate, "30");
        assert_eq!(c.upscaler, "dlss");
        assert_eq!(c.upscaler_scale, "performance");
        assert_eq!(c.frame_generation, "off");
        assert_eq!(c.reflex, "on");
        assert_eq!(c.resolution, "1440p");
        assert_eq!(c.preload_threads, "high");
        assert_eq!(c.perf_overlay, "mini");
        assert!(c.auto_applied);
    }

    #[test]
    fn a_4k_screen_on_an_8gb_card_outputs_1440p() {
        let r = recommend(
            &pc(VENDOR_NVIDIA, 8_000, 12, 16_000, (3840, 2160)),
            &Config::default(),
        );
        assert_eq!(r.config.resolution, "1440p");
    }

    #[test]
    fn big_cards_step_up_and_amd_gets_fsr_without_reflex() {
        let r = recommend(
            &pc(VENDOR_AMD, 16_000, 16, 32_000, (3840, 2160)),
            &Config::default(),
        );
        assert_eq!(r.config.console, "series-x");
        assert_eq!(r.config.upscaler, "fsr");
        assert_eq!(r.config.upscaler_scale, "quality");
        assert_eq!(r.config.reflex, "off");
        assert_eq!(r.config.resolution, "4k");
        // A 12 GB card with a small processor stays on Series S.
        let r = recommend(
            &pc(VENDOR_NVIDIA, 12_000, 8, 16_000, (1920, 1080)),
            &Config::default(),
        );
        assert_eq!(r.config.console, "series-s");
        assert_eq!(r.config.upscaler_scale, "balanced");
    }

    #[test]
    fn small_cards_and_little_memory_go_lighter() {
        let r = recommend(
            &pc(VENDOR_NVIDIA, 6_000, 8, 8_000, (2560, 1440)),
            &Config::default(),
        );
        assert_eq!(r.tier, "entry");
        assert_eq!(r.config.upscaler_scale, "ultra performance");
        assert_eq!(r.config.resolution, "1080p");
        assert_eq!(r.config.preload_threads, "low");
    }

    #[test]
    fn controls_and_folders_are_kept() {
        let base = Config {
            game_dir: r"D:\G".into(),
            controls: "pad".into(),
            prompts: "playstation".into(),
            extra_env: "X=1".into(),
            ..Config::default()
        };
        let r = recommend(&Specs::default(), &base);
        assert_eq!(r.tier, "unknown card");
        assert_eq!(r.config.game_dir, base.game_dir);
        assert_eq!(r.config.controls, "pad");
        assert_eq!(r.config.prompts, "playstation");
        assert_eq!(r.config.extra_env, "X=1");
        assert_eq!(r.config.upscaler, crate::config::DEFAULT);
        assert_eq!(r.config.resolution, crate::config::DEFAULT);
    }
}
