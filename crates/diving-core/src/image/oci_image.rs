use super::layer::normalize_tar_path;
use diving_model::{
    host_arch, platform_matches, DuplicateGroup, DuplicatePath, FileTreeItem, ImageFileInfo, Op,
};
use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Deserializer, Serialize};
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

pub static MEDIA_TYPE_IMAGE_INDEX: &str = "application/vnd.oci.image.index.v1+json";
pub static MEDIA_TYPE_DOCKER_SCHEMA2_MANIFEST: &str =
    "application/vnd.docker.distribution.manifest.v2+json";
pub static MEDIA_TYPE_MANIFEST_LIST: &str =
    "application/vnd.docker.distribution.manifest.list.v2+json";
pub static MEDIA_TYPE_OCI_MANIFEST: &str = "application/vnd.oci.image.manifest.v1+json";

#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageIndex {
    pub media_type: String,
    pub schema_version: i64,
    pub manifests: Vec<ImageIndexManifest>,
}

impl ImageIndex {
    pub fn guess_manifest(&self, arch: &str) -> Option<ImageIndexManifest> {
        let os = "linux";
        let mut os_match_manifests = vec![];
        let architecture = if arch.is_empty() { host_arch() } else { arch };
        for item in &self.manifests {
            if item.platform.os != os {
                continue;
            }
            if platform_matches(
                architecture,
                &item.platform.architecture,
                item.platform.variant.as_deref(),
            ) {
                return Some(item.clone());
            }
            os_match_manifests.push(item)
        }
        if let Some(&first) = os_match_manifests.first() {
            return Some(first.clone());
        }
        self.manifests.first().cloned()
    }
}

#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageIndexManifest {
    pub media_type: String,
    pub digest: String,
    pub size: i64,
    pub platform: ImageIndexPlatform,
    pub annotations: Option<ImageIndexAnnotations>,
}

#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageIndexPlatform {
    pub architecture: String,
    pub os: String,
    pub variant: Option<String>,
}

#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageIndexAnnotations {
    #[serde(rename = "vnd.docker.reference.digest")]
    pub vnd_docker_reference_digest: Option<String>,
    #[serde(rename = "vnd.docker.reference.type")]
    pub vnd_docker_reference_type: Option<String>,
}

#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageManifest {
    pub media_type: String,
    pub schema_version: i64,
    pub config: ImageManifestConfig,
    pub layers: Vec<ImageManifestLayer>,
}

#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageManifestConfig {
    pub media_type: String,
    pub digest: String,
    pub size: i64,
}

#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageManifestLayer {
    pub media_type: String,
    pub digest: String,
    pub size: u64,
}

#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageExtraInfo {
    #[serde(rename = "User")]
    pub user: Option<String>,
    #[serde(rename = "Env")]
    pub env: Option<Vec<String>>,
    #[serde(rename = "Labels")]
    pub labels: Option<HashMap<String, String>>,
    #[serde(rename = "Entrypoint")]
    pub entrypoint: Option<Vec<String>>,
    #[serde(rename = "Cmd")]
    pub cmd: Option<Vec<String>>,
    #[serde(rename = "ExposedPorts")]
    pub exposed_ports: Option<HashMap<String, serde_json::Value>>,
    #[serde(rename = "Healthcheck")]
    pub healthcheck: Option<serde_json::Value>,
    #[serde(rename = "WorkingDir")]
    pub working_dir: Option<String>,
    #[serde(rename = "Volumes")]
    pub volumes: Option<HashMap<String, serde_json::Value>>,
    #[serde(rename = "StopSignal")]
    pub stop_signal: Option<String>,
}

#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageConfig {
    pub architecture: String,
    #[serde(default, deserialize_with = "null_as_empty")]
    pub created: String,
    #[serde(default)]
    pub history: Vec<ImageHistory>,
    pub os: String,
    pub rootfs: ImageRootfs,
    pub config: Option<ImageExtraInfo>,
}

fn null_as_empty<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(Option::<String>::deserialize(deserializer)?.unwrap_or_default())
}

#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageHistory {
    #[serde(default, deserialize_with = "null_as_empty")]
    pub created: String,
    #[serde(rename = "created_by")]
    pub created_by: Option<String>,
    #[serde(rename = "empty_layer")]
    pub empty_layer: Option<bool>,
    pub comment: Option<String>,
}

#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageRootfs {
    #[serde(rename = "type")]
    pub type_field: String,
    #[serde(rename = "diff_ids")]
    pub diff_ids: Vec<String>,
}

const CHILD_MAP_THRESHOLD: usize = 8;

struct TreeNode<'a> {
    key: &'a str,
    item: FileTreeItem,
    children: Vec<TreeNode<'a>>,
    child_index: Option<FxHashMap<&'a str, usize>>,
}

impl<'a> TreeNode<'a> {
    fn into_file_tree_item(self) -> FileTreeItem {
        let mut item = self.item;
        item.children = self
            .children
            .into_iter()
            .map(TreeNode::into_file_tree_item)
            .collect();
        item
    }
}

fn lookup_child_index<'a>(
    nodes: &[TreeNode<'a>],
    index: &Option<FxHashMap<&'a str, usize>>,
    name: &str,
) -> Option<usize> {
    if let Some(map) = index {
        map.get(name).copied()
    } else {
        nodes.iter().position(|n| n.key == name)
    }
}

fn push_indexed_child<'a>(
    nodes: &mut Vec<TreeNode<'a>>,
    index: &mut Option<FxHashMap<&'a str, usize>>,
    name: &'a str,
    node: TreeNode<'a>,
) -> usize {
    let i = nodes.len();
    nodes.push(node);
    if let Some(map) = index {
        map.entry(name).or_insert(i);
    } else if nodes.len() > CHILD_MAP_THRESHOLD {
        let mut map = FxHashMap::with_capacity_and_hasher(nodes.len() * 2, Default::default());
        for (idx, child) in nodes.iter().enumerate() {
            map.entry(child.key).or_insert(idx);
        }
        *index = Some(map);
    }
    i
}

fn insert_tree_node<'a>(
    nodes: &mut Vec<TreeNode<'a>>,
    index: &mut Option<FxHashMap<&'a str, usize>>,
    segments: &[&'a str],
    leaf: FileTreeItem,
) {
    let Some((&name, rest)) = segments.split_first() else {
        return;
    };
    if rest.is_empty() {
        push_indexed_child(
            nodes,
            index,
            name,
            TreeNode {
                key: name,
                item: leaf,
                children: Vec::new(),
                child_index: None,
            },
        );
        return;
    }
    let idx = if let Some(i) = lookup_child_index(nodes, index, name) {
        nodes[i].item.size += leaf.size;
        i
    } else {
        let op = if leaf.op == Op::Modified {
            Op::Modified
        } else {
            Op::None
        };
        push_indexed_child(
            nodes,
            index,
            name,
            TreeNode {
                key: name,
                item: FileTreeItem {
                    name: name.to_string(),
                    size: leaf.size,
                    op,
                    ..Default::default()
                },
                children: Vec::new(),
                child_index: None,
            },
        )
    };
    let child = &mut nodes[idx];
    insert_tree_node(&mut child.children, &mut child.child_index, rest, leaf);
}

pub(crate) fn convert_files_to_file_tree_with_ops(
    files: &[ImageFileInfo],
    ops: &[Op],
) -> Vec<FileTreeItem> {
    let mut nodes: Vec<TreeNode<'_>> = Vec::new();
    let mut root_index: Option<FxHashMap<&str, usize>> = None;
    let mut arr: Vec<&str> = Vec::with_capacity(8);
    for (file, op) in files.iter().zip(ops.iter()) {
        let clean = normalize_tar_path(&file.path);
        arr.clear();
        arr.extend(clean.split('/').filter(|s| !s.is_empty() && *s != "."));
        if arr.is_empty() {
            continue;
        }
        let leaf = FileTreeItem {
            name: arr[arr.len() - 1].to_string(),
            link: file.link.clone(),
            size: file.size,
            mode: file.mode.clone(),
            uid: file.uid,
            gid: file.gid,
            op: op.clone(),
            ..Default::default()
        };
        insert_tree_node(&mut nodes, &mut root_index, &arr, leaf);
    }
    nodes
        .into_iter()
        .map(TreeNode::into_file_tree_item)
        .collect()
}

#[cfg(test)]
pub fn convert_files_to_file_tree(
    files: &[ImageFileInfo],
    modified_paths: &HashSet<String>,
) -> Vec<FileTreeItem> {
    let mut nodes: Vec<TreeNode<'_>> = Vec::new();
    let mut root_index: Option<FxHashMap<&str, usize>> = None;
    let mut arr: Vec<&str> = Vec::with_capacity(8);
    for file in files.iter() {
        let clean = normalize_tar_path(&file.path);
        arr.clear();
        arr.extend(clean.split('/').filter(|s| !s.is_empty() && *s != "."));
        if arr.is_empty() {
            continue;
        }
        let mut op = Op::None;
        if file.is_whiteout.is_some() {
            op = Op::Removed;
        } else if modified_paths.contains(clean) || modified_paths.contains(file.path.as_str()) {
            op = Op::Modified;
        }

        let leaf = FileTreeItem {
            name: arr[arr.len() - 1].to_string(),
            link: file.link.clone(),
            size: file.size,
            mode: file.mode.clone(),
            uid: file.uid,
            gid: file.gid,
            op,
            ..Default::default()
        };
        insert_tree_node(&mut nodes, &mut root_index, &arr, leaf);
    }
    nodes
        .into_iter()
        .map(TreeNode::into_file_tree_item)
        .collect()
}

// ---- Cross-layer duplicate file detection ---------------------------

pub(crate) const MIN_DUP_FILE_SIZE: u64 = 64 * 1024;
const MAX_DUP_CANDIDATES: usize = 500;
const DUP_PATHS_SAMPLE: usize = 8;

#[derive(Debug, Clone)]
struct DupLeaf {
    layer_idx: usize,
    path: String,
    name: String,
    size: u64,
}

fn walk_for_dup(
    items: &[FileTreeItem],
    path_buf: &mut String,
    layer_idx: usize,
    out: &mut Vec<DupLeaf>,
) {
    for item in items {
        let saved = path_buf.len();
        if saved > 0 {
            path_buf.push('/');
        }
        path_buf.push_str(&item.name);
        if item.children.is_empty() {
            if item.op != Op::Removed && item.size >= MIN_DUP_FILE_SIZE {
                out.push(DupLeaf {
                    layer_idx,
                    name: item.name.clone(),
                    size: item.size,
                    path: path_buf.clone(),
                });
            }
        } else {
            walk_for_dup(&item.children, path_buf, layer_idx, out);
        }
        path_buf.truncate(saved);
    }
}

pub(crate) struct DupCandidatePlan {
    leaves: Vec<DupLeaf>,
    candidate_idxs: Vec<usize>,
    pub(crate) by_layer: HashMap<usize, HashSet<String>>,
}

impl DupCandidatePlan {
    pub(crate) fn finish(self, hashes: &HashMap<(usize, String), String>) -> Vec<DuplicateGroup> {
        let mut by_hash: FxHashMap<String, Vec<usize>> = FxHashMap::default();
        for &i in &self.candidate_idxs {
            if let Some(h) = hashes.get(&(self.leaves[i].layer_idx, self.leaves[i].path.clone())) {
                by_hash.entry(h.clone()).or_default().push(i);
            }
        }
        let mut groups: Vec<DuplicateGroup> = Vec::new();
        for (hash, idxs) in by_hash {
            if idxs.len() < 2 {
                continue;
            }
            let mut layer_set = FxHashSet::default();
            for &i in &idxs {
                layer_set.insert(self.leaves[i].layer_idx);
            }
            if layer_set.len() < 2 {
                continue;
            }
            let size = self.leaves[idxs[0]].size;
            let count = idxs.len();
            let total_wasted = ((count as u64).saturating_sub(1)) * size;
            let mut paths: Vec<DuplicatePath> = idxs
                .iter()
                .map(|&i| DuplicatePath {
                    layer_index: self.leaves[i].layer_idx,
                    path: self.leaves[i].path.clone(),
                })
                .collect();
            paths.sort_by(|a, b| {
                a.layer_index
                    .cmp(&b.layer_index)
                    .then_with(|| a.path.cmp(&b.path))
            });
            paths.truncate(DUP_PATHS_SAMPLE);
            groups.push(DuplicateGroup {
                hash,
                size,
                count,
                total_wasted,
                paths,
            });
        }
        groups.sort_by_key(|g| Reverse(g.total_wasted));
        groups
    }
}

pub(crate) fn plan_cross_layer_duplicates(
    file_tree_list: &[Vec<FileTreeItem>],
) -> Option<DupCandidatePlan> {
    let mut leaves: Vec<DupLeaf> = Vec::new();
    let mut path_buf = String::with_capacity(128);
    for (idx, tree) in file_tree_list.iter().enumerate() {
        path_buf.clear();
        walk_for_dup(tree, &mut path_buf, idx, &mut leaves);
    }
    if leaves.len() < 2 {
        return None;
    }

    let mut by_ns: FxHashMap<(&str, u64), Vec<usize>> = FxHashMap::default();
    for (i, leaf) in leaves.iter().enumerate() {
        by_ns
            .entry((leaf.name.as_str(), leaf.size))
            .or_default()
            .push(i);
    }
    let mut candidate_idxs: Vec<usize> = Vec::new();
    for idxs in by_ns.values() {
        if idxs.len() < 2 {
            continue;
        }
        let mut seen_layers = FxHashSet::default();
        for &i in idxs {
            seen_layers.insert(leaves[i].layer_idx);
        }
        if seen_layers.len() < 2 {
            continue;
        }
        candidate_idxs.extend(idxs);
    }
    if candidate_idxs.is_empty() {
        return None;
    }
    candidate_idxs.sort_by_key(|&i| Reverse(leaves[i].size));
    candidate_idxs.truncate(MAX_DUP_CANDIDATES);

    let mut by_layer: HashMap<usize, HashSet<String>> = HashMap::new();
    for &i in &candidate_idxs {
        by_layer
            .entry(leaves[i].layer_idx)
            .or_default()
            .insert(leaves[i].path.clone());
    }

    Some(DupCandidatePlan {
        leaves,
        candidate_idxs,
        by_layer,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use diving_model::final_filesystem;

    #[test]
    fn final_filesystem_opaque_marker_before_new_files() {
        let entry = |path: &str, size: u64, whiteout: bool| ImageFileInfo {
            path: path.to_string(),
            size,
            is_whiteout: whiteout.then_some(true),
            is_opaque: whiteout.then_some(true),
            ..Default::default()
        };
        let lower = convert_files_to_file_tree(
            &[entry("cache/a", 5, false), entry("cache/b", 5, false)],
            &HashSet::new(),
        );
        let upper = convert_files_to_file_tree(
            &[entry("cache", 0, true), entry("cache/c", 7, false)],
            &HashSet::new(),
        );
        assert_eq!(upper.len(), 1, "files are filed under the marker");
        let fs = final_filesystem(&[lower, upper]);
        assert_eq!(fs.keys().collect::<Vec<_>>(), ["cache/c"]);
    }

    #[test]
    fn test_convert_files_to_file_tree_empty() {
        assert!(convert_files_to_file_tree(&[], &HashSet::new()).is_empty());
    }

    #[test]
    fn guess_manifest_handles_empty_index() {
        let index = ImageIndex::default();
        assert!(index.guess_manifest("amd64").is_none());
        assert!(index.guess_manifest("").is_none());
    }

    #[test]
    fn guess_manifest_prefers_arch_then_os_then_first() {
        let mk = |os: &str, arch: &str| ImageIndexManifest {
            platform: ImageIndexPlatform {
                os: os.to_string(),
                architecture: arch.to_string(),
                variant: None,
            },
            ..Default::default()
        };
        let index = ImageIndex {
            manifests: vec![
                mk("windows", "amd64"),
                mk("linux", "arm64"),
                mk("linux", "amd64"),
            ],
            ..Default::default()
        };
        let hit = index.guess_manifest("amd64").unwrap();
        assert_eq!(hit.platform.architecture, "amd64");
        assert_eq!(hit.platform.os, "linux");
        let arm = |variant: &str| ImageIndexManifest {
            platform: ImageIndexPlatform {
                os: "linux".to_string(),
                architecture: "arm".to_string(),
                variant: Some(variant.to_string()),
            },
            ..Default::default()
        };
        let index_arm = ImageIndex {
            manifests: vec![mk("linux", "amd64"), arm("v6"), arm("v7")],
            ..Default::default()
        };
        let pick = |arch: &str| index_arm.guess_manifest(arch).unwrap().platform.variant;
        assert_eq!(pick("arm/v7").as_deref(), Some("v7"));
        assert_eq!(pick("arm/v6").as_deref(), Some("v6"));
        assert_eq!(pick("arm").as_deref(), Some("v6"));
        let hit = index.guess_manifest("riscv64").unwrap();
        assert_eq!(hit.platform.os, "linux");
        assert_eq!(hit.platform.architecture, "arm64");
        let windows_only = ImageIndex {
            manifests: vec![mk("windows", "amd64")],
            ..Default::default()
        };
        assert_eq!(
            windows_only.guess_manifest("amd64").unwrap().platform.os,
            "windows"
        );
    }

    #[test]
    fn test_convert_files_to_file_tree_nested() {
        let files = vec![ImageFileInfo {
            path: "usr/local/bin/app".to_string(),
            size: 1024,
            ..Default::default()
        }];
        let tree = convert_files_to_file_tree(&files, &HashSet::new());
        assert_eq!(tree.len(), 1);
        assert_eq!(tree[0].name, "usr");
        assert_eq!(tree[0].size, 1024);
        assert_eq!(tree[0].children[0].name, "local");
        assert_eq!(tree[0].children[0].children[0].name, "bin");
        let leaf = &tree[0].children[0].children[0].children[0];
        assert_eq!(leaf.name, "app");
        assert_eq!(leaf.size, 1024);
    }

    #[test]
    fn test_convert_files_sibling_dirs_accumulate_size() {
        let files = vec![
            ImageFileInfo {
                path: "usr/bin/a".to_string(),
                size: 100,
                ..Default::default()
            },
            ImageFileInfo {
                path: "usr/bin/b".to_string(),
                size: 200,
                ..Default::default()
            },
        ];
        let tree = convert_files_to_file_tree(&files, &HashSet::new());
        assert_eq!(tree[0].size, 300);
    }

    #[test]
    fn image_history_accepts_missing_or_null_created() {
        use serde_json::from_str;

        let missing: ImageHistory = from_str(r#"{"created_by":"RUN true"}"#).unwrap();
        assert_eq!(missing.created, "");
        assert_eq!(missing.created_by.as_deref(), Some("RUN true"));

        let null_val: ImageHistory = from_str(r#"{"created":null,"empty_layer":true}"#).unwrap();
        assert_eq!(null_val.created, "");
        assert_eq!(null_val.empty_layer, Some(true));
    }

    #[test]
    fn convert_files_strips_dot_slash_and_ignores_root_opaque() {
        let files = vec![
            ImageFileInfo {
                path: "./".to_string(),
                ..Default::default()
            },
            ImageFileInfo {
                path: "".to_string(),
                is_whiteout: Some(true),
                is_opaque: Some(true),
                ..Default::default()
            },
            ImageFileInfo {
                path: "./etc/app.conf".to_string(),
                size: 42,
                ..Default::default()
            },
        ];
        let tree = convert_files_to_file_tree(&files, &HashSet::new());
        assert_eq!(tree.len(), 1);
        assert_eq!(tree[0].name, "etc");
        assert_eq!(tree[0].children[0].name, "app.conf");
        assert_eq!(tree[0].children[0].size, 42);
    }
}
