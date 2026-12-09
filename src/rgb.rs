// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 f0rsieXD

//! Lighting effect renderer: turns a palette, an effect and a moment in time
//! into one color per LED.

use crate::config::{Effect, Lighting};

type Rgb = [u8; 3];

fn lerp(a: Rgb, b: Rgb, t: f32) -> [f32; 3] {
    let t = t.clamp(0.0, 1.0);
    [0, 1, 2].map(|i| a[i] as f32 + (b[i] as f32 - a[i] as f32) * t)
}

/// Samples the palette at `x` in 0..=1. With `wrap` the last color blends
/// back into the first, which makes scrolling seamless.
pub fn sample(colors: &[Rgb], x: f32, wrap: bool) -> [f32; 3] {
    match colors.len() {
        0 => [255.0; 3],
        1 => colors[0].map(|c| c as f32),
        n => {
            if wrap {
                let pos = x.rem_euclid(1.0) * n as f32;
                let i = (pos.floor() as usize).min(n - 1);
                lerp(colors[i], colors[(i + 1) % n], pos - i as f32)
            } else {
                let pos = x.clamp(0.0, 1.0) * (n - 1) as f32;
                let i = (pos.floor() as usize).min(n - 2);
                lerp(colors[i], colors[i + 1], pos - i as f32)
            }
        }
    }
}

fn finish(c: [f32; 3], gain: f32) -> Rgb {
    c.map(|v| (v * gain).round().clamp(0.0, 255.0) as u8)
}

/// Renders `n` LEDs at time `t` (seconds). `temp` feeds the temperature
/// effect; without a reading it shows the cool end of the palette.
pub fn render(l: &Lighting, t: f64, n: usize, temp: Option<f32>, out: &mut Vec<Rgb>) {
    out.clear();
    if n == 0 {
        return;
    }
    let colors = l.active_palette();
    let gain = l.brightness.clamp(0.0, 1.0);
    let dir = if l.reverse { -1.0 } else { 1.0 };
    let phase = (t * l.speed as f64) as f32;
    let pos = |i: usize| if n > 1 { i as f32 / (n - 1) as f32 } else { 0.0 };

    match l.effect {
        Effect::Static => {
            out.resize(n, finish(sample(colors, 0.0, false), gain));
        }
        Effect::Gradient => {
            for i in 0..n {
                let x = if l.reverse { 1.0 - pos(i) } else { pos(i) };
                out.push(finish(sample(colors, x, false), gain));
            }
        }
        Effect::Wave => {
            for i in 0..n {
                let x = i as f32 / n as f32 - dir * phase * 0.25;
                out.push(finish(sample(colors, x, true), gain));
            }
        }
        Effect::Breathing => {
            // One breath lasts four seconds at speed 1; each breath shows
            // the next palette color.
            let cycle = phase / 4.0;
            let index = (cycle.floor().rem_euclid(colors.len() as f32)) as usize;
            let envelope = (cycle.fract() * std::f32::consts::PI).sin().powi(2);
            let c = colors[index.min(colors.len() - 1)].map(|c| c as f32);
            out.resize(n, finish(c, gain * envelope));
        }
        Effect::Cycle => {
            out.resize(n, finish(sample(colors, phase * 0.08, true), gain));
        }
        Effect::Comet => {
            let head = (dir * phase * 0.5).rem_euclid(1.0);
            let color = sample(colors, phase * 0.05, true);
            let tail = 0.35;
            for i in 0..n {
                // Distance behind the head, wrapping around the strip.
                let behind = (dir * (head - i as f32 / n as f32)).rem_euclid(1.0);
                let glow = if behind < tail { (1.0 - behind / tail).powi(2) } else { 0.0 };
                out.push(finish(color, gain * (0.04 + 0.96 * glow)));
            }
        }
        Effect::Temperature => {
            let span = (l.temp_max - l.temp_min).max(1.0);
            let x = temp.map(|v| (v - l.temp_min) / span).unwrap_or(0.0);
            out.resize(n, finish(sample(colors, x, false), gain));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Palette;

    fn lighting(effect: Effect, colors: &[Rgb]) -> Lighting {
        Lighting {
            effect,
            palettes: vec![Palette { name: "t".into(), colors: colors.to_vec() }],
            palette: 0,
            brightness: 1.0,
            ..Lighting::default()
        }
    }

    #[test]
    fn sample_hits_endpoints() {
        let c = [[0, 0, 0], [100, 100, 100], [200, 200, 200]];
        assert_eq!(sample(&c, 0.0, false), [0.0; 3]);
        assert_eq!(sample(&c, 1.0, false), [200.0; 3]);
        assert_eq!(sample(&c, 0.5, false), [100.0; 3]);
        // Wrapping at 1.0 lands back on the first color.
        assert_eq!(sample(&c, 1.0, true), [0.0; 3]);
        assert_eq!(sample(&c, -0.0, true), [0.0; 3]);
    }

    #[test]
    fn every_effect_fills_every_led() {
        let colors = [[255, 0, 0], [0, 255, 0], [0, 0, 255]];
        let mut out = Vec::new();
        for effect in Effect::ALL {
            for n in [1usize, 2, 3, 60, 120] {
                for t in [0.0, 0.37, 12.5, 100_000.25] {
                    for reverse in [false, true] {
                        let mut l = lighting(effect, &colors);
                        l.reverse = reverse;
                        render(&l, t, n, Some(60.0), &mut out);
                        assert_eq!(out.len(), n, "{effect:?}");
                    }
                }
            }
        }
        render(&lighting(Effect::Wave, &colors), 1.0, 0, None, &mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn single_color_and_empty_palettes_are_safe() {
        let mut out = Vec::new();
        for effect in Effect::ALL {
            render(&lighting(effect, &[[10, 20, 30]]), 3.3, 8, None, &mut out);
            assert_eq!(out.len(), 8);
            render(&lighting(effect, &[]), 3.3, 8, None, &mut out);
            assert_eq!(out.len(), 8);
        }
    }

    #[test]
    fn temperature_maps_range_to_palette() {
        let colors = [[0, 0, 255], [255, 0, 0]];
        let l = lighting(Effect::Temperature, &colors);
        let mut out = Vec::new();
        render(&l, 0.0, 1, Some(l.temp_min - 10.0), &mut out);
        assert_eq!(out[0], [0, 0, 255]);
        render(&l, 0.0, 1, Some(l.temp_max + 10.0), &mut out);
        assert_eq!(out[0], [255, 0, 0]);
    }

    #[test]
    fn brightness_scales_output() {
        let mut l = lighting(Effect::Static, &[[200, 100, 50]]);
        l.brightness = 0.5;
        let mut out = Vec::new();
        render(&l, 0.0, 1, None, &mut out);
        assert_eq!(out[0], [100, 50, 25]);
    }
}
