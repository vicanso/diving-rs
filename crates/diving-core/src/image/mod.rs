mod elf;
mod layer;
mod local;
mod oci_image;
mod pipeline;
mod registry;
mod registry_auth;
mod scan;

pub(crate) use diving_model::{
    is_local_registry, match_host_specificity, parse_image_info, registry_host,
    DockerAnalyzeResult, ImageFileInfo, ImageInfo, ImagePreview, RegistryRule,
    REGISTRY_LOCAL_CONTAINER, REGISTRY_LOCAL_DOCKER, REGISTRY_LOCAL_FILE, REGISTRY_LOCAL_PODMAN,
};
pub use layer::{get_file_content_from_layer, get_file_head_from_layer, stream_file_from_layer};
pub(crate) use layer::{hash_files_from_layer, TarIndex, IO_BUF_SIZE};
pub(crate) use local::LocalManifest;
pub use local::{
    is_local_runtime_installed, list_local_images, ordered_local_runtimes,
    parse_local_images_output, remove_local_image,
};
pub(crate) use pipeline::{
    analyze_once, analyze_or_last_known, preview_image, PipelineContext, PipelineOptions,
};
pub use registry::is_private_or_loopback_host;
pub(crate) use registry::RegistryCaches;
pub(crate) use registry_auth::{load_docker_config, DockerConfig, RegistryRuleSet};
pub use registry_auth::{resolve_explicit, RegistryCredentials};
