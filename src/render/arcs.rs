use super::arc_mesh::{ArcPoint, ArcSpan, HEAD_TRIANGLES, arc_color};
use super::notes::Window;
use super::*;
use crate::chart::ArcColor;

#[derive(Clone, Copy)]
struct Surface {
    sprite: Sprite,
    radius: f64,
    trace: bool,
    trace_color: [u8; 3],
    color: ArcColor,
    alpha: f32,
}

impl Surface {
    fn color(&self, height: f64, z: f64) -> Color {
        let color = if self.trace {
            [
                self.trace_color[0],
                self.trace_color[1],
                self.trace_color[2],
                125,
            ]
        } else {
            arc_color(self.color, (height - 1.) / 4.5)
        };
        tint(color, self.alpha * arc_fade(z))
    }
}

fn arc_fade(z: f64) -> f32 {
    ((0.9 - z.abs()) / 0.25).clamp(0., 1.) as f32
}

enum SkyMesh {
    Roof(Surface, ArcSpan),
    Head(Surface, ArcPoint, f64),
    Indicator(ArcPoint, ArcColor),
    Cursor(ArcPoint, bool, bool),
    Tap(ArcPoint, f64, TapStyle),
}

#[derive(Clone, Copy)]
pub(super) struct TapStyle {
    pub width: f64,
    pub color: Color,
}

pub(super) struct SkyItem {
    order: i8,
    depth: f32,
    mesh: SkyMesh,
}

impl Scene<'_> {
    pub(super) fn collect_sky(&mut self, chart: &Chart, now: f64) {
        for group in chart.groups.iter().filter(|g| g.is_visible_at(now)) {
            let window = Window::new(group, now, self);
            for note in window.notes() {
                if let Kind::Arc(arc) = &note.kind {
                    self.arc(note, arc, window);
                }
            }
        }
    }

    fn enqueue(&mut self, mesh: SkyMesh, y: f64, z: f64, order: i8) {
        let x = match &mesh {
            SkyMesh::Roof(_, span) => (span.start.xy[0] + span.end.xy[0]) * 0.5,
            SkyMesh::Head(_, p, _)
            | SkyMesh::Indicator(p, _)
            | SkyMesh::Cursor(p, ..)
            | SkyMesh::Tap(p, ..) => p.xy[0],
        };
        self.sky_items.push(SkyItem {
            order,
            depth: self.camera.depth(x, 1. + 4.5 * y, z),
            mesh,
        });
    }

    pub(super) fn paint_sky(&mut self) {
        // Transparent renderers in different timing groups share one camera.
        // Sort the bounds of each mesh, independently of the note's start time.
        let mut items = std::mem::take(&mut self.sky_items);
        items.sort_by(|a, b| a.order.cmp(&b.order).then(b.depth.total_cmp(&a.depth)));
        for item in items.drain(..) {
            match item.mesh {
                SkyMesh::Roof(s, span) => self.arc_roof(&s, span),
                SkyMesh::Head(s, p, dir) => self.arc_end_faces(&s, p, dir),
                SkyMesh::Indicator(p, color) => self.height_indicator(p, color),
                SkyMesh::Cursor(p, active, trace) => self.arc_cursor(p, active, trace),
                SkyMesh::Tap(p, length, style) => self.sky_tap(p.xy, p.z, length, style, false),
            }
        }
        self.sky_items = items;
    }

    fn arc(&mut self, n: &Note, a: &Arc, window: Window<'_>) {
        if a.tap_width.is_none() {
            self.arc_body(n, a, window);
        }
        if !a.taps.is_empty() {
            self.arc_taps(n, a, window);
        }
    }

    fn arc_taps(&mut self, n: &Note, a: &Arc, window: Window<'_>) {
        let at = |t| ArcPoint::new((a.point(n.phase(t)), window.depth(t)));
        let style = TapStyle {
            width: a.tap_width.unwrap_or(1.),
            color: if a.designant && a.fx.is_none() {
                [255, 51, 102, 255]
            } else {
                WHITE
            },
        };
        for &tap in &a.taps {
            if f64::from(tap) >= window.now {
                let raw = at(tap.into());
                let p = ArcPoint::new(window.group.tap_position(raw.xy, raw.z));
                if (0. ..=1.).contains(&p.z) {
                    let length = (window.note_length(p.z) / 4.).max(1.);
                    self.sky_tap(p.xy, p.z, length, style, true);
                    self.enqueue(
                        SkyMesh::Tap(p, length, style),
                        p.xy[1],
                        p.z + 0.006 * length,
                        0,
                    );
                }
            }
        }
    }

    fn arc_body(&mut self, n: &Note, a: &Arc, window: Window<'_>) {
        let onset = f64::from(n.t);
        let start = window.now.max(onset);
        let end = window.far.min(f64::from(n.end));
        if end < start {
            return;
        }

        let at = |t| ArcPoint::new((a.point(n.phase(t)), window.depth(t)));
        let active = onset < window.now;
        let judging = f64::from(a.chain_start) < window.now && !a.trace && !window.group.noinput;
        let surface = Surface {
            sprite: self.skin.get(if judging {
                "ArcBodyHighlight"
            } else {
                "ArcBody"
            }),
            radius: if a.trace { 0.15 } else { 0.9 },
            trace: a.trace,
            trace_color: if a.designant {
                [255, 51, 102]
            } else {
                window.group.trace_color.unwrap_or([145, 120, 170])
            },
            color: a.color,
            alpha: if a.trace && n.t == n.end { 0.5 } else { 1. },
        };
        let step = self.arc_sampling.step(n, a);
        let mut front = at(start);
        let mut direction = 1.;

        // Keep the tessellation anchored to onset, including the partly consumed first segment.
        for (t0, t1) in ArcSampling::intervals(n, start, end, step).rev() {
            let mut span = ArcSpan::new(at(t0), at(t1));
            if t1 == t0 {
                span.end.xy = a.b;
            } else {
                let dz = span.end.z - span.start.z;
                let cut = if active && t0 <= start && dz != 0. {
                    -span.start.z / dz
                } else {
                    (start - t0) / (t1 - t0)
                };
                span = span.slice(cut, (end - t0) / (t1 - t0));
            }
            if t0 <= start {
                // An active cap is attached to the judgement plane, including at a BPM stop.
                if active {
                    span.start.z = 0.;
                }
                front = span.start;
                direction = if span.end.z < front.z { -1. } else { 1. };
            }
            if let Some(visible) = span.visible() {
                let y = (visible.start.xy[1] + visible.end.xy[1]) / 2.;
                let z = (visible.start.z + visible.end.z) / 2.;
                self.arc_shadow(&surface, &visible);
                self.enqueue(SkyMesh::Roof(surface, visible), y, z, 0);
            }
        }

        if (0. ..=1.).contains(&front.z) {
            if !active && !a.trace && (a.head || a.a[1] != a.b[1]) {
                self.enqueue(SkyMesh::Indicator(front, a.color), front.xy[1], front.z, -1);
            }
            if a.head && start < onset + step {
                self.enqueue(
                    SkyMesh::Head(surface, front, direction),
                    front.xy[1],
                    front.z,
                    0,
                );
            }
            if active || (a.head && !a.trace) {
                let order = if active { -1 } else { 2 };
                self.enqueue(
                    SkyMesh::Cursor(front, active, a.trace),
                    front.xy[1],
                    0.,
                    order,
                );
            }
        }
    }

    fn arc_shadow(&mut self, s: &Surface, span: &ArcSpan) {
        let edges = |p: ArcPoint| {
            let half = s.radius / 8.5;
            [[p.xy[0] - half, 0., p.z], [p.xy[0] + half, 0., p.z]]
        };
        let shade = |p: ArcPoint| {
            let alpha = if s.trace {
                125. * 0.104
            } else {
                191. * 0.172775
            };
            tint([0, 0, 0, alpha as u8], s.alpha * arc_fade(p.z))
        };
        let [a, b] = edges(span.end);
        let [c, d] = edges(span.start);
        let (far, near) = (shade(span.end), shade(span.start));
        self.world_quad([a, b, d, c], self.skin.get("white"), [far, far, near, near]);
    }

    fn arc_roof(&mut self, s: &Surface, span: ArcSpan) {
        let p = span.start.section(s.radius);
        let q = span.end.section(s.radius);
        let mut sprite = s.sprite;
        let [_, top, _, bottom] = sprite.uv;
        sprite.uv[1] = bottom + (top - bottom) * span.end.v as f32;
        sprite.uv[3] = bottom + (top - bottom) * span.start.v as f32;

        for edge in [0, 2] {
            let corners = [q[1], q[edge], p[edge], p[1]];
            let colors = corners.map(|[_, h, z]| s.color(h, z));
            self.world_quad(corners, sprite, colors);
        }
    }

    fn arc_end_faces(&mut self, s: &Surface, front: ArcPoint, direction: f64) {
        // BuildHead has its own UVs and only these two visible triangles.
        let points = front.head(s.radius, direction);
        let [left, top, right, bottom] = s.sprite.uv;
        let uv = [[left, bottom], [right, bottom], [right, top], [right, top]];
        let verts = [0, 1, 2, 3]
            .map(|i| self.world_vertex(points[i], uv[i], s.color(points[i][1], front.z)));
        self.vertices.extend(HEAD_TRIANGLES.map(|i| verts[i]));
    }

    fn height_indicator(&mut self, p: ArcPoint, color: ArcColor) {
        let [x, y] = p.xy;
        let h = 1. + 4.5 * y - 0.45;
        let half = 2.34 * 0.51 / (2. * 8.5);
        self.world_quad(
            [
                [x - half, h, p.z],
                [x + half, h, p.z],
                [x + half, 0., p.z],
                [x - half, 0., p.z],
            ],
            self.skin.get("HeightIndicator"),
            [tint(arc_color(color, y), arc_fade(p.z)); 4],
        );
    }

    fn arc_cursor(&mut self, p: ArcPoint, active: bool, trace: bool) {
        let [x, y] = p.xy;
        let h = 1. + 4.5 * y;
        let (scale, alpha) = match (active, trace) {
            (true, true) => (0.21, 0.5),
            (true, false) => (0.35, 1.),
            (false, _) => (0.35 + 0.5 * p.z, 1. - p.z),
        };
        let half = 2.56 * scale * 0.5;
        let dx = half / 8.5;
        self.world_quad(
            [
                [x - dx, h + half, 0.],
                [x + dx, h + half, 0.],
                [x + dx, h - half, 0.],
                [x - dx, h - half, 0.],
            ],
            self.skin.get("ArcCap"),
            [tint(WHITE, alpha as f32); 4],
        );
    }
}
