//! Pure final-filesystem reconstruction, top-3 layer attribution, and squarified Treemap layout.

use std::collections::BTreeMap;

use diving_model::{FileTreeItem, Op};
use rustc_hash::FxHashMap;

/// Reconstructed node of the container's final visible filesystem.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FsNode {
    pub name: Box<str>,
    pub size: u64,
    pub layer: Option<u32>,
    pub children: Box<[FsNode]>,
}

impl FsNode {
    pub fn file(name: &str, size: u64, layer: usize) -> Self {
        Self {
            name: Box::from(name),
            size,
            layer: u32::try_from(layer).ok(),
            children: Box::default(),
        }
    }

    pub fn dir(name: &str, mut children: Vec<FsNode>) -> Self {
        let mut total = 0u64;
        for c in &children {
            total = total.saturating_add(c.size);
        }
        children.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.name.cmp(&b.name)));
        Self {
            name: Box::from(name),
            size: total,
            layer: None,
            children: children.into_boxed_slice(),
        }
    }

    pub fn layer_index(&self) -> Option<usize> {
        self.layer.map(|v| v as usize)
    }

    pub fn child(&self, name: &str) -> Option<&FsNode> {
        self.children.iter().find(|c| &*c.name == name)
    }

    pub fn is_dir(&self) -> bool {
        !self.children.is_empty()
    }
}

enum BuildEntry {
    File { size: u64, layer: u32 },
    Dir(BuildDir),
}

struct BuildDir {
    children: FxHashMap<String, BuildEntry>,
}

impl BuildDir {
    fn new() -> Self {
        Self {
            children: FxHashMap::default(),
        }
    }

    fn ensure_dir(&mut self, seg: &str) -> &mut BuildDir {
        if !matches!(self.children.get(seg), Some(BuildEntry::Dir(_))) {
            self.children
                .insert(seg.to_owned(), BuildEntry::Dir(BuildDir::new()));
        }
        match self.children.get_mut(seg) {
            Some(BuildEntry::Dir(dir)) => dir,
            _ => unreachable!("inserted BuildDir"),
        }
    }

    fn remove_multi_segment(&mut self, item: &FileTreeItem, is_root: bool) {
        let mut first = true;
        let mut segs = item.name.split('/').filter(move |s| {
            if s.is_empty() || (first && is_root && *s == ".") {
                return false;
            }
            first = false;
            true
        });
        let Some(mut current) = segs.next() else {
            return;
        };
        let mut cursor = self;
        for next in segs {
            let Some(BuildEntry::Dir(sub)) = cursor.children.get_mut(current) else {
                return;
            };
            cursor = sub;
            current = next;
        }
        if item.op == Op::Removed {
            cursor.children.remove(current);
        }
        if !item.children.is_empty()
            && let Some(BuildEntry::Dir(sub)) = cursor.children.get_mut(current)
        {
            sub.apply_removals(&item.children, false);
        }
    }

    fn apply_removals(&mut self, items: &[FileTreeItem], is_root: bool) {
        for item in items {
            let name = item.name.as_str();
            if is_root && name == "." {
                if !item.children.is_empty() {
                    self.apply_removals(&item.children, false);
                }
                continue;
            }
            if !name.contains('/') {
                if item.op == Op::Removed && !name.is_empty() {
                    self.children.remove(name);
                }
                if !item.children.is_empty()
                    && let Some(BuildEntry::Dir(sub)) = self.children.get_mut(name)
                {
                    sub.apply_removals(&item.children, false);
                }
                continue;
            }
            self.remove_multi_segment(item, is_root);
        }
    }

    fn add_multi_segment(&mut self, item: &FileTreeItem, layer: u32, is_root: bool) {
        let mut first = true;
        let mut segs = item.name.split('/').filter(move |s| {
            if s.is_empty() || (first && is_root && *s == ".") {
                return false;
            }
            first = false;
            true
        });
        let Some(mut current) = segs.next() else {
            return;
        };
        let mut cursor = self;
        for next in segs {
            cursor = cursor.ensure_dir(current);
            current = next;
        }
        if !item.children.is_empty() {
            cursor
                .ensure_dir(current)
                .apply_additions(&item.children, layer, false);
        } else if item.op != Op::Removed {
            cursor.children.insert(
                current.to_owned(),
                BuildEntry::File {
                    size: item.size,
                    layer,
                },
            );
        }
    }

    fn apply_additions(&mut self, items: &[FileTreeItem], layer: u32, is_root: bool) {
        if self.children.is_empty() && !items.is_empty() {
            self.children.reserve(items.len());
        }
        for item in items {
            let name = item.name.as_str();
            if is_root && name == "." {
                if !item.children.is_empty() {
                    self.apply_additions(&item.children, layer, false);
                }
                continue;
            }
            if !name.contains('/') {
                if !item.children.is_empty() {
                    self.ensure_dir(name)
                        .apply_additions(&item.children, layer, false);
                } else if !name.is_empty() && item.op != Op::Removed {
                    self.children.insert(
                        name.to_owned(),
                        BuildEntry::File {
                            size: item.size,
                            layer,
                        },
                    );
                }
                continue;
            }
            self.add_multi_segment(item, layer, is_root);
        }
    }

    fn into_fs_node(self, name: &str) -> FsNode {
        let mut total = 0u64;
        let mut children = Vec::with_capacity(self.children.len());
        for (child_name, entry) in self.children {
            let node = match entry {
                BuildEntry::File { size, layer } => {
                    total = total.saturating_add(size);
                    FsNode {
                        name: child_name.into_boxed_str(),
                        size,
                        layer: Some(layer),
                        children: Box::default(),
                    }
                }
                BuildEntry::Dir(dir) => {
                    let fs_dir = dir.into_fs_node(&child_name);
                    total = total.saturating_add(fs_dir.size);
                    fs_dir
                }
            };
            children.push(node);
        }
        children.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.name.cmp(&b.name)));
        FsNode {
            name: Box::from(name),
            size: total,
            layer: None,
            children: children.into_boxed_slice(),
        }
    }
}

/// Merges per-layer file trees into the final visible container filesystem.
pub fn build_final_tree(file_tree_list: &[Vec<FileTreeItem>]) -> FsNode {
    let mut root = BuildDir::new();
    for (layer_idx, tree) in file_tree_list.iter().enumerate() {
        if tree.is_empty() {
            continue;
        }
        let layer_u32 = u32::try_from(layer_idx).unwrap_or(u32::MAX);
        root.apply_removals(tree, true);
        root.apply_additions(tree, layer_u32, true);
    }
    root.into_fs_node("/")
}

pub fn join_child_path(prefix: &str, name: &str) -> String {
    if prefix.is_empty() {
        name.to_owned()
    } else {
        format!("{prefix}/{name}")
    }
}

/// Resolves a node along breadcrumb `segments` and returns `(node, resolved_prefix)`.
pub fn find_fs_node_with_prefix<'a>(root: &'a FsNode, segments: &[String]) -> (&'a FsNode, String) {
    let mut cursor = root;
    let mut prefix = String::new();
    for seg in segments {
        let Some(child) = cursor.child(seg) else {
            break;
        };
        if !prefix.is_empty() {
            prefix.push('/');
        }
        prefix.push_str(&child.name);
        cursor = child;
    }
    (cursor, prefix)
}

/// Resolves a node along breadcrumb `segments`, falling back cleanly to the deepest valid prefix.
pub fn find_fs_node<'a>(root: &'a FsNode, segments: &[String]) -> &'a FsNode {
    find_fs_node_with_prefix(root, segments).0
}

/// Accumulates visible byte counts per 0-based layer index inside `node`.
pub fn layer_bytes(node: &FsNode) -> BTreeMap<usize, u64> {
    fn walk(n: &FsNode, out: &mut BTreeMap<usize, u64>) {
        if n.children.is_empty() {
            if let Some(layer) = n.layer_index() {
                *out.entry(layer).or_insert(0) += n.size;
            }
            return;
        }
        for child in n.children.iter() {
            walk(child, out);
        }
    }
    let mut out = BTreeMap::new();
    walk(node, &mut out);
    out
}

/// Returns `(layer_idx, share_0_to_1)` for the layer owning the most bytes inside `node`.
pub fn dominant_layer(node: &FsNode) -> Option<(usize, f32)> {
    if node.size == 0 {
        return None;
    }
    let bytes = layer_bytes(node);
    bytes
        .into_iter()
        .max_by(|(la, ba), (lb, bb)| ba.cmp(bb).then_with(|| lb.cmp(la)))
        .map(|(layer, count)| (layer, (count as f64 / node.size as f64) as f32))
}

/// Top three layers (0-based index, visible bytes) ordered descending by byte contribution.
pub fn top_three_layers(root: &FsNode) -> Vec<(usize, u64)> {
    let mut pairs: Vec<(usize, u64)> = layer_bytes(root)
        .into_iter()
        .filter(|&(_, bytes)| bytes > 0)
        .collect();
    pairs.sort_by(|(la, ba), (lb, bb)| bb.cmp(ba).then_with(|| la.cmp(lb)));
    pairs.truncate(3);
    pairs
}

/// Axis-aligned layout box in logical points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TreemapRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// Bruls-Huizing-van Wijk squarified treemap layout for descending positive `values`.
pub fn squarify(values: &[f64], w: f32, h: f32) -> Vec<TreemapRect> {
    let total: f64 = values.iter().sum();
    if total <= 0.0 || w <= 0.0 || h <= 0.0 {
        return vec![
            TreemapRect {
                x: 0.0,
                y: 0.0,
                w: 0.0,
                h: 0.0,
            };
            values.len()
        ];
    }

    fn worst_stats(sum: f64, min_v: f64, max_v: f64, side2: f64) -> f64 {
        if sum <= 0.0 || side2 <= 0.0 || min_v <= 0.0 {
            return f64::INFINITY;
        }
        let sum2 = sum * sum;
        ((side2 * max_v) / sum2).max(sum2 / (side2 * min_v))
    }

    let scale = (w as f64 * h as f64) / total;
    let areas: Vec<f64> = values.iter().map(|v| (*v * scale).max(0.0)).collect();
    let mut rects = Vec::with_capacity(values.len());
    let mut x = 0.0f64;
    let mut y = 0.0f64;
    let mut width = w as f64;
    let mut height = h as f64;
    let mut i = 0usize;

    while i < areas.len() {
        if areas[i] <= 0.0 {
            rects.push(TreemapRect {
                x: x as f32,
                y: y as f32,
                w: 0.0,
                h: 0.0,
            });
            i += 1;
            continue;
        }
        let side = width.min(height).max(1e-6);
        let side2 = side * side;
        let mut row_sum = areas[i];
        let mut row_min = areas[i];
        let mut row_max = areas[i];
        let mut j = i + 1;
        while j < areas.len() && areas[j] > 0.0 {
            let next = areas[j];
            let next_sum = row_sum + next;
            let next_min = row_min.min(next);
            let next_max = row_max.max(next);
            if worst_stats(next_sum, next_min, next_max, side2)
                <= worst_stats(row_sum, row_min, row_max, side2)
            {
                row_sum = next_sum;
                row_min = next_min;
                row_max = next_max;
                j += 1;
            } else {
                break;
            }
        }

        let row = &areas[i..j];
        if width >= height {
            let col_w = (row_sum / height.max(1e-6)).min(width);
            let mut cy = y;
            for &area in row {
                let rh = area / col_w.max(1e-6);
                rects.push(TreemapRect {
                    x: x as f32,
                    y: cy as f32,
                    w: col_w as f32,
                    h: rh as f32,
                });
                cy += rh;
            }
            x += col_w;
            width = (width - col_w).max(0.0);
        } else {
            let row_h = (row_sum / width.max(1e-6)).min(height);
            let mut cx = x;
            for &area in row {
                let rw = area / row_h.max(1e-6);
                rects.push(TreemapRect {
                    x: cx as f32,
                    y: y as f32,
                    w: rw as f32,
                    h: row_h as f32,
                });
                cx += rw;
            }
            y += row_h;
            height = (height - row_h).max(0.0);
        }
        i = j;
    }

    rects
}

/// Level-2 child tile nested inside an enlarged parent directory tile.
#[derive(Debug, Clone, PartialEq)]
pub struct TreemapChildTile {
    pub name: String,
    pub path: String,
    pub size: u64,
    pub is_dir: bool,
    pub layer: Option<usize>,
    pub layer_share: f32,
    pub color_slot: usize,
    pub rect: TreemapRect,
}

/// Level-1 treemap block plus optional level-2 nested tiles.
#[derive(Debug, Clone, PartialEq)]
pub struct TreemapTile {
    pub name: String,
    pub path: String,
    pub size: u64,
    pub is_dir: bool,
    pub layer: Option<usize>,
    pub layer_share: f32,
    pub color_slot: usize,
    pub rect: TreemapRect,
    pub children: Vec<TreemapChildTile>,
}

/// Resolves the legend/treemap color slot (`1..=3` for top layers, `0` for others).
pub fn slot_for_layer(layer: Option<usize>, top_layers: &[usize]) -> usize {
    layer
        .and_then(|idx| top_layers.iter().position(|top| *top == idx))
        .map_or(0, |pos| pos + 1)
}

fn sorted_nonzero_children(node: &FsNode) -> Vec<&FsNode> {
    node.children.iter().filter(|c| c.size > 0).collect()
}

/// Computes level-1 squarified treemap tiles and nested level-2 tiles inside spacious folders.
pub fn layout_treemap_tiles_at(
    node: &FsNode,
    prefix: &str,
    w: f32,
    h: f32,
    top_layers: &[usize],
) -> Vec<TreemapTile> {
    let items = sorted_nonzero_children(node);
    if items.is_empty() {
        return Vec::new();
    }
    let values: Vec<f64> = items.iter().map(|c| c.size as f64).collect();
    let rects = squarify(&values, w, h);

    items
        .into_iter()
        .zip(rects)
        .map(|(child, rect)| {
            let dom = dominant_layer(child);
            let layer = dom.map(|(l, _)| l).or_else(|| child.layer_index());
            let layer_share = dom.map_or(1.0, |(_, share)| share);
            let color_slot = slot_for_layer(layer, top_layers);
            let child_path = join_child_path(prefix, &child.name);

            let children = if child.is_dir() && rect.w >= 84.0 && rect.h >= 58.0 {
                let inner_w = (rect.w - 4.0).max(0.0);
                let inner_h = (rect.h - 22.0).max(0.0);
                let sub_items = sorted_nonzero_children(child);
                let sub_values: Vec<f64> = sub_items.iter().map(|c| c.size as f64).collect();
                let sub_rects = squarify(&sub_values, inner_w, inner_h);
                sub_items
                    .into_iter()
                    .zip(sub_rects)
                    .filter(|(_, r)| r.w >= 4.0 && r.h >= 4.0)
                    .map(|(grand, r)| {
                        let g_dom = dominant_layer(grand);
                        let g_layer = g_dom.map(|(l, _)| l).or_else(|| grand.layer_index());
                        let g_share = g_dom.map_or(1.0, |(_, s)| s);
                        TreemapChildTile {
                            name: grand.name.to_string(),
                            path: join_child_path(&child_path, &grand.name),
                            size: grand.size,
                            is_dir: grand.is_dir(),
                            layer: g_layer,
                            layer_share: g_share,
                            color_slot: slot_for_layer(g_layer, top_layers),
                            rect: TreemapRect {
                                x: r.x + 2.0,
                                y: r.y + 20.0,
                                w: r.w,
                                h: r.h,
                            },
                        }
                    })
                    .collect()
            } else {
                Vec::new()
            };

            TreemapTile {
                name: child.name.to_string(),
                path: child_path,
                size: child.size,
                is_dir: child.is_dir(),
                layer,
                layer_share,
                color_slot,
                rect,
                children,
            }
        })
        .collect()
}

/// Computes level-1 squarified treemap tiles relative to `node`.
pub fn layout_treemap_tiles(
    node: &FsNode,
    w: f32,
    h: f32,
    top_layers: &[usize],
) -> Vec<TreemapTile> {
    layout_treemap_tiles_at(node, "", w, h, top_layers)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, size: u64, op: Op) -> FileTreeItem {
        FileTreeItem {
            name: name.to_owned(),
            size,
            op,
            ..Default::default()
        }
    }

    fn dir(name: &str, size: u64, op: Op, children: Vec<FileTreeItem>) -> FileTreeItem {
        FileTreeItem {
            name: name.to_owned(),
            size,
            op,
            children,
            ..Default::default()
        }
    }

    #[test]
    fn build_final_tree_applies_whiteouts_overwrites_and_sizes() {
        let layer0 = vec![
            dir(
                "usr",
                150,
                Op::None,
                vec![file("keep", 100, Op::None), file("drop", 50, Op::None)],
            ),
            file("cfg", 20, Op::None),
        ];
        let layer1 = vec![
            dir("usr", 0, Op::None, vec![file("drop", 0, Op::Removed)]),
            file("cfg", 40, Op::Modified),
            file("new", 60, Op::None),
        ];

        let root = build_final_tree(&[layer0, layer1]);
        assert_eq!(root.size, 200);
        let usr = root.child("usr").expect("usr dir");
        assert_eq!(usr.size, 100);
        assert!(usr.child("drop").is_none());
        assert_eq!(usr.child("keep").and_then(|n| n.layer_index()), Some(0));
        assert_eq!(
            root.child("cfg").map(|n| (n.size, n.layer_index())),
            Some((40, Some(1)))
        );
        assert_eq!(
            root.child("new").map(|n| (n.size, n.layer_index())),
            Some((60, Some(1)))
        );

        let top = top_three_layers(&root);
        assert_eq!(top, vec![(0, 100), (1, 100)]);

        let (sub_node, prefix) = find_fs_node_with_prefix(&root, &["usr".to_owned()]);
        assert_eq!(prefix, "usr");
        let tiles = layout_treemap_tiles_at(sub_node, &prefix, 200.0, 200.0, &[0, 1]);
        assert_eq!(tiles.len(), 1);
        assert_eq!(tiles[0].path, "usr/keep");
    }

    #[test]
    fn squarify_fills_viewport_without_out_of_bounds_rects() {
        let rects = squarify(&[60.0, 30.0, 10.0], 300.0, 200.0);
        assert_eq!(rects.len(), 3);
        let mut total_area = 0.0f32;
        for r in rects {
            assert!(r.x >= -0.01 && r.y >= -0.01);
            assert!(r.x + r.w <= 300.05 && r.y + r.h <= 200.05);
            assert!(r.w > 0.0 && r.h > 0.0);
            total_area += r.w * r.h;
        }
        assert!((total_area - 60_000.0).abs() < 1.0);
    }
}
