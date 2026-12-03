use super::{Chart, Connection, Group, Hit, Kind, Note, Sound, Timing};
use anyhow::{Result, ensure};
use std::collections::HashSet;

fn prepare_group(g: &mut Group, main: &[Timing]) {
    if g.timings.is_empty() {
        g.timings = main.to_vec()
    }
    g.timings.sort_by_key(|p| p.t);
    g.visibility.sort_by_key(|&(t, _)| t);
    for j in 1..g.timings.len() {
        let prev = g.timings[j - 1];
        let p = &mut g.timings[j];
        p.pos = prev.pos + (p.t as f64 - prev.t as f64) * prev.bpm / 60000.;
    }
    g.forward = g.timings.iter().all(|p| p.bpm >= 0.);
    g.notes.sort_by_key(|n| n.t);
}

fn connect_arcs(g: &mut Group) {
    // Only tails within Plus's 9 ms join window can suppress a head.
    let mut tails: Vec<_> = g
        .notes
        .iter()
        .enumerate()
        .filter_map(|(id, n)| match &n.kind {
            Kind::Arc(a) if a.tap_width.is_none() => Some((n.end, id, a.b, (a.trace, a.designant))),
            _ => None,
        })
        .collect();
    tails.sort_unstable_by_key(|t| t.0);

    // Judging a coloured arc highlights the whole connected group. Branches and
    // coincident zero-length arcs can have more than one matching neighbour.
    let mut parents: Vec<_> = (0..g.notes.len()).collect();
    let mut max_end = i32::MIN;
    for (id, n) in g.notes.iter_mut().enumerate() {
        max_end = max_end.max(n.end);
        g.ends.push(max_end);
        let Kind::Arc(a) = &mut n.kind else { continue };
        let begin = tails.partition_point(|v| v.0 < n.t.saturating_sub(9));
        for &(_, other, p, trace) in tails[begin..]
            .iter()
            .take_while(|v| v.0 <= n.t.saturating_add(9))
        {
            if id == other
                || trace != (a.trace, a.designant)
                || a.tap_width.is_some()
                || (p[0] - a.a[0]).abs() >= 0.1
                || (p[1] - a.a[1]).abs() >= 0.01
            {
                continue;
            }

            a.head = false;
            let first = chain_root(&mut parents, id);
            let second = chain_root(&mut parents, other);
            parents[first.max(second)] = first.min(second);
        }
    }

    for id in 0..g.notes.len() {
        let start = g.notes[chain_root(&mut parents, id)].t;
        if let Kind::Arc(a) = &mut g.notes[id].kind {
            a.chain_start = start;
        }
    }
}

fn chain_root(parents: &mut [usize], mut id: usize) -> usize {
    while parents[id] != id {
        parents[id] = parents[parents[id]];
        id = parents[id];
    }
    id
}

impl Group {
    fn tick_interval(&self, start: i32, density: f64) -> f64 {
        let bpm = self.timing(f64::from(start)).bpm.abs();
        60000. / bpm / if bpm >= 255. { 1. } else { 2. } / density
    }

    pub fn unjudged_hold_alpha(&self, note: &Note, now: f64) -> f32 {
        let elapsed = now - f64::from(note.t);
        if elapsed <= 0. {
            return 1.;
        }
        if !self.fading_holds {
            return 0.5;
        }

        // The fadingholds renderer measures elapsed time against its first judge tick.
        let length = f64::from(note.end) - f64::from(note.t);
        let interval = self.tick_interval(note.t, self.density);
        let first = if length >= 2. * interval {
            interval
        } else {
            length * 0.5
        };
        1. - (elapsed / first.floor().max(1.)).min(0.5) as f32
    }
}

fn long_ticks(n: &Note, g: &Group, density: f64, head: bool, out: &mut Vec<i32>) -> Result<()> {
    let step = g.tick_interval(n.t, density);
    let count = ((n.end as f64 - n.t as f64) / step).floor() as usize;
    ensure!(count < 1_000_000, "excessive judgement density");
    if step.is_infinite() && matches!(n.kind, Kind::Arc(_)) {
        out.push(n.t)
    } else if count <= usize::from(head) {
        out.push(((i64::from(n.t) + i64::from(n.end)) / 2) as i32)
    } else {
        for j in usize::from(head)..count {
            out.push((n.t as f64 + j as f64 * step) as i32)
        }
    }
    Ok(())
}

#[derive(Default)]
struct Judgements {
    ticks: Vec<i32>,
    sounds: Vec<(i32, Sound)>,
    hits: Vec<Hit>,
}

impl Judgements {
    fn add(&mut self, n: &Note, g: &Group, density: f64) -> Result<()> {
        let mut long_start = None;
        match &n.kind {
            Kind::Tap(l) | Kind::Hold(l) => {
                self.sounds.push((n.t, Sound::Tap));

                if matches!(n.kind, Kind::Tap(_)) {
                    self.hits.push(Hit {
                        t: n.t,
                        xy: [(*l as f64 - 1.5) / 2., 0.],
                        sky: false,
                        sustained: false,
                    });
                    self.ticks.push(n.t)
                } else {
                    long_start = Some(true)
                }
            }
            Kind::Arc(a) if a.designant => return Ok(()),
            Kind::Arc(a) => {
                if !a.trace && n.end > n.t {
                    self.sounds.push((n.t, Sound::Arc));
                    long_start = Some(a.head)
                }
                for &s in &a.taps {
                    self.sounds
                        .push((s, a.fx.clone().map(Sound::Custom).unwrap_or(Sound::Arc)));
                    self.ticks.push(s);
                    self.hits.push(Hit {
                        t: s,
                        xy: a.point(n.phase(s as f64)),
                        sky: true,
                        sustained: false,
                    });
                }
            }
        }
        if let Some(head) = long_start {
            let begin = self.ticks.len();
            long_ticks(n, g, density, head, &mut self.ticks)?;
            self.hits.extend(self.ticks[begin..].iter().map(|&t| {
                let (xy, sky) = match &n.kind {
                    Kind::Hold(lane) => ([(*lane as f64 - 1.5) / 2., 0.], false),
                    Kind::Arc(a) => (a.point(n.phase(f64::from(t))), true),
                    Kind::Tap(_) => unreachable!(),
                };
                Hit {
                    t,
                    xy,
                    sky,
                    sustained: true,
                }
            }));
        }
        Ok(())
    }

    fn sorted(mut self) -> Self {
        self.ticks.sort_unstable();
        self.sounds.sort_by_key(|v| v.0);
        self.hits.sort_by_key(|v| v.t);
        let mut seen = HashSet::new();
        self.sounds.retain(|s| seen.insert(s.clone()));
        self
    }
}

fn connections(groups: &[Group]) -> Vec<Connection> {
    let mut floors = Vec::new();
    for (group, g) in groups.iter().enumerate().filter(|(_, g)| !g.noinput) {
        for n in &g.notes {
            if let Kind::Tap(l) = n.kind {
                floors.push((n.t, l, group));
            }
        }
    }
    floors.sort_unstable_by_key(|e| e.0);

    let mut links = Vec::new();
    for (group, g) in groups.iter().enumerate().filter(|(_, g)| !g.noinput) {
        for n in &g.notes {
            let Kind::Arc(a) = &n.kind else { continue };
            if a.designant || (n.t == n.end && a.tap_width.is_none()) {
                continue;
            }
            for &t in &a.taps {
                let first = floors.partition_point(|e| e.0 < t.saturating_sub(1));
                for &(ft, l, fg) in floors[first..]
                    .iter()
                    .take_while(|e| e.0 <= t.saturating_add(1))
                {
                    links.push(Connection {
                        t,
                        lane: l,
                        floor_group: fg,
                        floor_t: ft,
                        sky: a.point(n.phase(t as f64)),
                        sky_group: group,
                    });
                }
            }
        }
    }
    links.sort_unstable_by_key(|c| c.t);
    links
}

pub(super) fn compile(
    mut groups: Vec<Group>,
    offset: i32,
    density: f64,
    controls: super::SceneControls,
) -> Result<Chart> {
    ensure!(!groups[0].timings.is_empty(), "main group has no timing");
    let main = groups[0].timings.clone();
    let mut judgements = Judgements::default();

    for g in &mut groups {
        g.density = density;
        prepare_group(g, &main);
        connect_arcs(g);
        if !g.noinput {
            g.notes
                .iter()
                .try_for_each(|n| judgements.add(n, g, density))?;
        }
    }
    let Judgements {
        ticks,
        sounds,
        hits,
    } = judgements.sorted();

    let base = groups[0]
        .timings
        .iter()
        .map(|p| p.bpm.abs())
        .find(|&b| b > 0.)
        .unwrap_or(120.);
    Ok(Chart {
        warnings: Vec::new(),
        metadata: Vec::new(),
        controls,
        links: connections(&groups),
        offset,
        groups,
        ticks,
        sounds,
        hits,
        base,
    })
}
