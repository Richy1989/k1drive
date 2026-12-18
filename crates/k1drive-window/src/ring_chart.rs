//! The Space page's ring chart of a directory ([`RingChart`]): its items on the first ring,
//! theirs on the next, as many rings as its tree is deep and at most [`RINGS`], each sector's
//! angle its share of the size; what is too narrow to draw is one sector of smaller items in its
//! directory. And which sector lies under a point ([`find_target`]). All in a 1000 × 1000 box
//! with the centre at (500, 500), angles clockwise from the top.

use std::f64::consts::{PI, TAU};

use k1drive_dbus::rows::SpaceUsage;

use crate::space_tree::{SpaceItemKind, SpaceTree, SHOWN};

/// How many rings a chart has at most: the levels asked of the service.
pub const RINGS: u32 = 4;

/// The size a chart is drawn by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SizeBasis {
    #[default]
    Cloud,
    Device,
}

impl SizeBasis {
    pub fn bytes(self, usage: &SpaceUsage) -> u64 {
        match self {
            Self::Cloud => usage.cloud_bytes,
            Self::Device => usage.device_bytes,
        }
    }
}

/// The radius of the centre, which goes up; the first ring starts there.
pub const CENTRE_RADIUS: f64 = 124.0;
const OUTER_EDGE: f64 = 480.0;
/// A sector whose arc at its ring's inner edge is shorter than this joins its directory's
/// smaller items: about 10 px on a chart 700 px across.
const SMALLEST_ARC: f64 = 14.0;
/// A sector of the first ring whose arc through its middle is this long shows its name.
const LABELLED_ARC: f64 = 110.0;

/// What a sector stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SectorItem {
    Item(usize),
    /// The items of `directory` too narrow to draw: how many, and their bytes.
    SmallerItems { directory: usize, items: u64, bytes: u64 },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Sector {
    pub item: SectorItem,
    pub ring: usize,
    pub start: f64,
    pub end: f64,
    pub fill: (u8, u8, u8),
    /// Its outline as SVG path commands.
    pub path: String,
}

/// A name written on a sector of the first ring: its centre and its width, in the box.
#[derive(Debug, Clone, PartialEq)]
pub struct Label {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub item: usize,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct RingChart {
    pub rings: usize,
    pub sectors: Vec<Sector>,
    pub labels: Vec<Label>,
}

/// What lies under a point of the chart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointTarget {
    Centre,
    Sector(usize),
    Nothing,
}

fn step(rings: usize) -> f64 {
    (OUTER_EDGE - CENTRE_RADIUS) / rings as f64
}

fn inner_radius(rings: usize, ring: usize) -> f64 {
    CENTRE_RADIUS + ring as f64 * step(rings)
}

/// The narrowest sector the ring `ring` of a chart of `rings` draws.
fn smallest_sweep(rings: usize, ring: usize) -> f64 {
    SMALLEST_ARC / inner_radius(rings, ring)
}

/// The share of a directory below which no ring of a chart draws an item: what the service
/// may fold into smaller items before it answers.
pub fn smallest_share() -> f64 {
    smallest_sweep(RINGS as usize, RINGS as usize - 1) / TAU
}

impl RingChart {
    fn inner_radius(&self, ring: usize) -> f64 {
        inner_radius(self.rings, ring)
    }

    fn outer_radius(&self, ring: usize) -> f64 {
        inner_radius(self.rings, ring + 1)
    }
}

fn point(radius: f64, angle: f64) -> (f64, f64) {
    (500.0 + radius * angle.sin(), 500.0 - radius * angle.cos())
}

/// The SVG commands of the part of a ring between the radii `inner` and `outer` and the angles
/// `start` and `end`; an arc wider than a half turn is drawn as two.
fn annular_sector(inner: f64, outer: f64, start: f64, end: f64) -> String {
    let mut angles = vec![start];
    if end - start > PI {
        angles.push((start + end) / 2.0);
    }
    angles.push(end);
    let mut commands = String::new();
    let (x, y) = point(outer, start);
    commands += &format!("M {x:.2} {y:.2} ");
    for &angle in &angles[1..] {
        let (x, y) = point(outer, angle);
        commands += &format!("A {outer:.2} {outer:.2} 0 0 1 {x:.2} {y:.2} ");
    }
    let (x, y) = point(inner, end);
    commands += &format!("L {x:.2} {y:.2} ");
    for &angle in angles.iter().rev().skip(1) {
        let (x, y) = point(inner, angle);
        commands += &format!("A {inner:.2} {inner:.2} 0 0 0 {x:.2} {y:.2} ");
    }
    commands += "Z";
    commands
}

fn hsv(hue: f64, saturation: f64, value: f64) -> (u8, u8, u8) {
    let c = value * saturation;
    let h = hue.rem_euclid(360.0) / 60.0;
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = value - c;
    let to = |v: f64| ((v + m) * 255.0).round() as u8;
    (to(r), to(g), to(b))
}

/// The colour of a sector, one rule on every ring: an item of the first ring has the hue of the
/// angle it starts at, so the first ring goes round the colour wheel, and everything outward of
/// it has its colour, unchanged; the parts of the quota are grey.
fn colour_of(tree: &SpaceTree, item: SectorItem, hue: f64) -> (u8, u8, u8) {
    let kind = match item {
        SectorItem::Item(at) => tree.items[at].kind,
        SectorItem::SmallerItems { .. } => SpaceItemKind::File,
    };
    match kind {
        SpaceItemKind::RecycleBin => (128, 134, 145),
        SpaceItemKind::OtherServices => (146, 152, 163),
        SpaceItemKind::VersionsAndOther => (163, 170, 182),
        _ => hsv(hue, 0.58, 0.93),
    }
}

/// The rings the items below `item` fill, at most `limit`: a directory of files alone fills one.
fn rings_below(tree: &SpaceTree, item: usize, basis: SizeBasis, limit: usize) -> usize {
    if limit == 0 {
        return 0;
    }
    let mut deepest = 0;
    for &child in &tree.items[item].children {
        if basis.bytes(&tree.items[child].usage) == 0 {
            continue;
        }
        let below = if tree.items[child].kind == SpaceItemKind::Directory { rings_below(tree, child, basis, limit - 1) } else { 0 };
        deepest = deepest.max(1 + below);
        if deepest == limit {
            break;
        }
    }
    deepest
}

/// The chart of `tree`'s directory by `basis`: fewer rings than [`RINGS`] when its tree is not
/// that deep, so the rings keep their breadth.
pub fn lay_out(tree: &SpaceTree, basis: SizeBasis) -> RingChart {
    let rings = rings_below(tree, SHOWN, basis, RINGS as usize).max(1);
    let mut chart = RingChart { rings, sectors: Vec::new(), labels: Vec::new() };
    place_children(tree, SHOWN, basis, 0, (0.0, TAU), None, &mut chart);
    chart
}

/// The items of `directory` between the angles `arc` on the ring `ring`, and theirs outward;
/// `hue` is the colour of the first-ring item they are below, none on the first ring.
fn place_children(tree: &SpaceTree, directory: usize, basis: SizeBasis, ring: usize, arc: (f64, f64), hue: Option<f64>, chart: &mut RingChart) {
    let total = basis.bytes(&tree.items[directory].usage);
    if total == 0 || ring >= chart.rings {
        return;
    }
    let (start, end) = arc;
    let mut children: Vec<usize> =
        tree.items[directory].children.iter().copied().filter(|&child| basis.bytes(&tree.items[child].usage) > 0).collect();
    children.sort_by_key(|&child| std::cmp::Reverse(basis.bytes(&tree.items[child].usage)));
    let mut cursor = start;
    let (mut smaller_items, mut smaller_bytes) = (0u64, 0u64);
    for child in children {
        let bytes = basis.bytes(&tree.items[child].usage);
        let sweep = (end - start) * bytes as f64 / total as f64;
        // What the service folded joins what is too narrow here.
        if let SpaceItemKind::SmallerItems { items } = tree.items[child].kind {
            smaller_items += items;
            smaller_bytes += bytes;
            continue;
        }
        if sweep < smallest_sweep(chart.rings, ring) {
            smaller_items += 1;
            smaller_bytes += bytes;
            continue;
        }
        let child_hue = hue.unwrap_or(cursor.to_degrees());
        push_sector(tree, chart, SectorItem::Item(child), ring, (cursor, cursor + sweep), child_hue);
        let middle = (chart.inner_radius(0) + chart.outer_radius(0)) / 2.0;
        let breadth = chart.outer_radius(0) - chart.inner_radius(0);
        if ring == 0 && sweep * middle >= LABELLED_ARC {
            let (x, y) = point(middle, cursor + sweep / 2.0);
            chart.labels.push(Label { x, y, width: breadth.min(sweep * middle * 0.8) - 8.0, item: child });
        }
        if tree.items[child].kind == SpaceItemKind::Directory {
            place_children(tree, child, basis, ring + 1, (cursor, cursor + sweep), Some(child_hue), chart);
        }
        cursor += sweep;
    }
    let smaller_sweep = (end - start) * smaller_bytes as f64 / total as f64;
    if smaller_items > 0 && smaller_sweep >= smallest_sweep(chart.rings, ring) / 2.0 {
        let item = SectorItem::SmallerItems { directory, items: smaller_items, bytes: smaller_bytes };
        push_sector(tree, chart, item, ring, (cursor, cursor + smaller_sweep), hue.unwrap_or(cursor.to_degrees()));
    }
}

fn push_sector(tree: &SpaceTree, chart: &mut RingChart, item: SectorItem, ring: usize, arc: (f64, f64), hue: f64) {
    let fill = colour_of(tree, item, hue);
    let path = annular_sector(chart.inner_radius(ring), chart.outer_radius(ring), arc.0, arc.1);
    chart.sectors.push(Sector { item, ring, start: arc.0, end: arc.1, fill, path });
}

/// What lies under the point (`x`, `y`) of the 1000 × 1000 box.
pub fn find_target(chart: &RingChart, x: f64, y: f64) -> PointTarget {
    let (dx, dy) = (x - 500.0, y - 500.0);
    let radius = dx.hypot(dy);
    if radius <= CENTRE_RADIUS {
        return PointTarget::Centre;
    }
    if chart.rings == 0 {
        return PointTarget::Nothing;
    }
    let ring = ((radius - CENTRE_RADIUS) / step(chart.rings)) as usize;
    if ring >= chart.rings {
        return PointTarget::Nothing;
    }
    let angle = dx.atan2(-dy).rem_euclid(TAU);
    chart
        .sectors
        .iter()
        .position(|sector| sector.ring == ring && sector.start <= angle && angle < sector.end)
        .map_or(PointTarget::Nothing, PointTarget::Sector)
}

#[cfg(test)]
mod tests;
