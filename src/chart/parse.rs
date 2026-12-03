use super::{Arc, ArcColor, Chart, Ease, Group, Kind, Note, Timing};
use anyhow::{Context, Result, bail, ensure};

fn num(x: &str) -> Result<f64> {
    let n: f64 = x.trim().parse()?;
    ensure!(n.is_finite(), "non-finite number");
    Ok(n)
}

fn i(x: &str) -> Result<i32> {
    Ok(x.trim().parse()?)
}

fn lane(value: &str, warnings: &mut Vec<String>) -> Result<Option<u8>> {
    if let Ok(lane @ 0..=5) = value.parse::<u8>() {
        return Ok(Some(lane));
    }
    num(value)?;
    warnings.push(format!(
        "skipped floor note with invalid lane {value} (expected integer 0–5)"
    ));
    Ok(None)
}

fn fields<'a>(s: &'a str, key: &str) -> Result<Vec<&'a str>> {
    let f = s
        .strip_prefix(key)
        .and_then(|z| z.strip_prefix('('))
        .and_then(|z| z.strip_suffix(')'))
        .context("malformed event")?;
    Ok(f.split(',').map(str::trim).collect())
}

fn args<'a>(s: &'a str, key: &str, n: usize) -> Result<Vec<&'a str>> {
    let v = fields(s, key)?;
    ensure!(v.len() == n, "expected {n} arguments");
    Ok(v)
}

fn parse_note(line: &str, g: &mut Group, warnings: &mut Vec<String>) -> Result<()> {
    if line.starts_with("timing(") {
        let v = args(line, "timing", 3)?;
        num(v[2])?; // Beats per bar controls the editor grid.
        g.timings.push(Timing {
            t: i(v[0])?,
            bpm: num(v[1])?,
            pos: 0.,
        });
        return Ok(());
    }
    if line.starts_with("flick(") {
        let v = args(line, "flick", 5)?;
        g.flicks.push(super::Flick {
            time: i(v[0])?,
            position: [num(v[1])?, num(v[2])?],
            direction: [num(v[3])?, num(v[4])?],
        });
        return Ok(());
    }

    let (t, end, kind) = if line.starts_with('(') {
        let v = args(line, "", 2)?;
        let t = i(v[0])?;
        let Some(lane) = lane(v[1], warnings)? else {
            return Ok(());
        };
        (t, t, Kind::Tap(lane))
    } else if line.starts_with("hold(") {
        let v = args(line, "hold", 3)?;
        let Some(lane) = lane(v[2], warnings)? else {
            return Ok(());
        };
        (i(v[0])?, i(v[1])?, Kind::Hold(lane))
    } else if line.starts_with("arc(") {
        parse_arc(line, warnings)?
    } else {
        bail!(
            "unsupported AFF event: {}",
            line.split('(').next().unwrap_or(line)
        )
    };
    g.notes.push(Note {
        t: t.min(end),
        end: t.max(end),
        kind,
    });
    Ok(())
}

fn easing(value: &str) -> Result<[Ease; 2]> {
    use Ease::*;
    Ok(match value {
        "s" => [Linear, Linear],
        "b" => [Bezier, Bezier],
        "si" => [In, Linear],
        "so" => [Out, Linear],
        "sisi" => [In, In],
        "siso" => [In, Out],
        "sosi" => [Out, In],
        "soso" => [Out, Out],
        x => bail!("unsupported arc easing {x}"),
    })
}

fn parse_arc(line: &str, warnings: &mut Vec<String>) -> Result<(i32, i32, Kind)> {
    let (body, sky) = if let Some((a, b)) = line.split_once('[') {
        (a, b.strip_suffix(']').context("missing ]")?)
    } else {
        (line, "")
    };
    let v = fields(body, "arc")?;
    ensure!(
        matches!(v.len(), 10 | 11),
        "expected 10 or 11 arc arguments"
    );
    let smoothness = v.get(10).map(|x| num(x)).transpose()?.unwrap_or(1.).max(1.);
    // Arcade-plus repairs inverted timestamps while preserving the written endpoints.
    let (start, end) = (i(v[0])?, i(v[1])?);
    let (t, e) = (start.min(end), start.max(end));
    let ease = easing(v[4])?;
    let mut taps = if sky.is_empty() {
        vec![]
    } else {
        sky.split(',')
            .map(|s| i(args(s.trim(), "arctap", 1)?[0]))
            .collect::<Result<Vec<_>>>()?
    };
    taps.retain(|&tap| {
        let inside = (t..=e).contains(&tap);
        if !inside {
            warnings.push(format!("skipped arctap {tap} outside its arc ({t}–{e})"));
        }
        inside
    });
    let color: u8 = v[7].parse()?;
    let designant = v[9] == "designant";
    let trace = match v[9] {
        "true" | "designant" => true,
        "false" => false,
        mode => bail!("unsupported arc line type {mode}"),
    };
    let mut a = [num(v[2])?, num(v[5])?];
    let mut b = [num(v[3])?, num(v[6])?];
    let wide = color == 3 && !trace && t == e && a[1] == b[1];
    let color = match color {
        0 => ArcColor::Blue,
        1 => ArcColor::Red,
        2 => ArcColor::Green,
        3 if trace || wide => ArcColor::Special,
        _ => bail!("unsupported arc color {color}"),
    };
    let tap_width = wide.then(|| 2. * (b[0] - a[0]).abs());
    if wide {
        a[0] = (a[0] + b[0]) / 2.;
        b[0] = a[0];
        taps.push(t);
    }
    Ok((
        t,
        e,
        Kind::Arc(Arc {
            a,
            b,
            designant,
            tap_width,
            ease,
            color,
            trace,
            smoothness,
            head: true,
            chain_start: t,
            taps,
            fx: v[8].ends_with("_wav").then(|| v[8].to_owned()),
        }),
    ))
}

impl super::SceneControls {
    fn parse_camera(&mut self, event: &str) -> Result<()> {
        use super::camera::{CameraEase, CameraEvent};
        let v = args(event, "camera", 9)?;
        let duration = i(v[8])?;
        ensure!(duration >= 0, "negative camera duration");
        let number = |n: usize| -> Result<f32> { Ok(num(v[n])? as f32) };
        self.movement.0.push(CameraEvent {
            start: i(v[0])?,
            duration,
            ease: CameraEase::parse(v[7])?,
            movement: [-number(1)? / 100., number(2)? / 100., number(3)? / 100.],
            rotation: [-number(5)?, -number(4)?, number(6)?],
        });
        Ok(())
    }

    fn parse_event(
        &mut self,
        event: &str,
        group: &mut Group,
        warnings: &mut Vec<String>,
    ) -> Result<()> {
        let v = fields(event, "scenecontrol")?;
        ensure!(v.len() >= 2, "expected a scenecontrol time and name");
        let time = i(v[0])?;
        match (v[1], &v[2..]) {
            ("init", [] | [_, _]) => {
                self.distortion.fade(time, 0., 0)?;
                self.debris.fade(time, 0., 0)?;
                self.display.push(time, 0., 1.)
            }
            ("arcahvdistort", []) => self.distortion.fade(time, 0., 0),
            ("arcahvdebris", [seconds, alpha]) => self.debris.fade(time, num(seconds)?, i(alpha)?),
            ("arcahvdistort", [seconds, alpha]) => {
                self.distortion.fade(time, num(seconds)?, i(alpha)?)
            }
            ("redline", [seconds, parameter]) => {
                i(parameter)?;
                self.redlines.push(time, num(seconds)?)
            }
            ("trackhide", []) => self.display.push(time, 1000., 0.),
            ("trackshow", []) => self.display.push(time, 1000., 1.),
            ("trackdisplay", [seconds, alpha]) => {
                let alpha = i(alpha)?;
                ensure!(
                    (0..=255).contains(&alpha),
                    "expected track alpha from 0 to 255"
                );
                self.display
                    .push(time, num(seconds)? * 1000., f64::from(alpha) / 255.)
            }
            (name @ ("hidegroup" | "enwidenlanes" | "enwidencamera"), [duration, value]) => {
                let duration = num(duration)?;
                let enabled = match i(value)? {
                    0 => false,
                    1 => true,
                    _ => bail!("{name} expects 0 or 1"),
                };
                match name {
                    "hidegroup" => group.visibility.push((time, !enabled)),
                    "enwidenlanes" => self.lanes.push(time, duration, enabled)?,
                    _ => self.camera.push(time, duration, enabled)?,
                }
                Ok(())
            }
            (
                "redline" | "trackdisplay" | "trackhide" | "trackshow" | "init" | "arcahvdebris"
                | "arcahvdistort" | "hidegroup" | "enwidenlanes" | "enwidencamera",
                _,
            ) => bail!("invalid arguments for scenecontrol {}", v[1]),
            (name, [] | [_, _]) if !name.is_empty() => {
                group.extensions.push(event.to_owned());
                warnings.push(format!(
                    "custom scenecontrol {name} requires its external controller to render"
                ));
                Ok(())
            }
            _ => bail!("invalid scenecontrol event"),
        }
    }
}

fn parse_modifiers(tag: &str, warnings: &mut Vec<String>) -> Result<Group> {
    let mut group = Group::default();
    let mut angles = [0.; 2];
    for attr in tag.split('_').filter(|a| !a.is_empty()) {
        if attr == "noinput" {
            group.noinput = true;
        } else if attr == "fadingholds" {
            group.fading_holds = true;
        } else if let Some(rgb) = attr.strip_prefix("tracecol") {
            ensure!(
                rgb.len() == 6 && rgb.bytes().all(|c| c.is_ascii_hexdigit()),
                "expected tracecolRRGGBB"
            );
            let rgb = u32::from_str_radix(rgb, 16)?.to_be_bytes();
            group.trace_color = Some([rgb[1], rgb[2], rgb[3]]);
        } else if let Some(x) = attr.strip_prefix("anglex") {
            angles[0] = (f64::from(i(x)?) / 10.).to_radians();
        } else if let Some(y) = attr.strip_prefix("angley") {
            angles[1] = (f64::from(i(y)?) / 10.).to_radians();
        } else {
            group.extensions.push(attr.to_owned());
            warnings.push(format!("unrecognized timinggroup modifier {attr}"));
        }
    }
    if angles != [0., 0.] {
        let (sx, cx) = angles[0].sin_cos();
        let (sy, cy) = angles[1].sin_cos();
        group.tap_direction = Some([-sy * cx, sx, cy * cx]);
    }

    Ok(group)
}

struct Parser {
    controls: super::SceneControls,
    groups: Vec<Group>,
    group: usize,
    body: bool,
    metadata: Vec<(String, String)>,
    offset: i32,
    density: f64,
}

impl Parser {
    fn line(&mut self, l: &str, warnings: &mut Vec<String>) -> Result<()> {
        if !self.body {
            if l == "-" {
                self.body = true;
                return Ok(());
            }
            let (k, v) = l.split_once(':').context("expected AFF header or '-'")?;
            match k.trim() {
                "AudioOffset" => self.offset = i(v)?,
                "TimingPointDensityFactor" => {
                    self.density = num(v)?;
                    ensure!(self.density > 0., "invalid tick density")
                }
                key if !key.is_empty() => self.metadata.push((key.to_owned(), v.trim().to_owned())),
                _ => bail!("empty header name"),
            }
            return Ok(());
        }

        if let Some(tag) = l
            .strip_prefix("timinggroup(")
            .and_then(|s| s.strip_suffix("){"))
        {
            ensure!(self.group == 0, "nested timinggroup");
            let group = parse_modifiers(tag, warnings)?;
            self.group = self.groups.len();
            self.groups.push(group);
            return Ok(());
        }

        if l == "};" {
            ensure!(self.group != 0, "unexpected group end");
            self.group = 0;
            return Ok(());
        }

        let event = l.strip_suffix(';').context("missing semicolon")?;
        let group = &mut self.groups[self.group];
        if event.starts_with("scenecontrol(") {
            return self.controls.parse_event(event, group, warnings);
        }
        if event.starts_with("camera(") {
            return self.controls.parse_camera(event);
        }
        parse_note(event, group, warnings)
    }
}

pub fn parse(src: &str) -> Result<Chart> {
    let mut parser = Parser {
        controls: Default::default(),
        groups: vec![Group::default()],
        group: 0,
        body: false,
        metadata: Vec::new(),
        offset: 0,
        density: 1.,
    };

    let mut warnings = Vec::new();
    let mut messages = Vec::new();
    let mut pending = String::new();
    let mut start = 1;
    for (index, raw) in src.trim_start_matches('\u{feff}').lines().enumerate() {
        let line = raw.split("//").next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if !parser.body {
            parser
                .line(line, &mut messages)
                .with_context(|| format!("AFF line {}: {line}", index + 1))?;
            continue;
        }

        for part in line.split_inclusive([';', '{']) {
            if part.trim().is_empty() {
                continue;
            }
            if pending.is_empty() {
                start = index + 1;
            }
            // Whitespace between tokens is optional. Preserve it inside malformed numbers.
            for token in part.split_whitespace() {
                let word = |c: char| c.is_alphanumeric() || matches!(c, '.' | '_');
                if pending.ends_with(word) && token.starts_with(word) {
                    pending.push(' ');
                }
                pending.push_str(token);
            }
            if part.ends_with([';', '{']) {
                parser
                    .line(&pending, &mut messages)
                    .with_context(|| format!("AFF line {start}: {pending}"))?;
                warnings.extend(messages.drain(..).map(|m| (start, m)));
                pending.clear();
            }
        }
    }
    ensure!(
        pending.is_empty(),
        "AFF line {start}: incomplete event {pending}"
    );
    ensure!(
        parser.body && parser.group == 0,
        "missing header separator or unclosed group"
    );

    parser.controls.sort();
    let mut chart = super::index::compile(
        parser.groups,
        parser.offset,
        parser.density,
        parser.controls,
    )?;
    chart.metadata = parser.metadata;
    chart.warnings = warnings;
    Ok(chart)
}
