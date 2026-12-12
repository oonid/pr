use sha2::Digest;
use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

pub const OCI_IMAGE_INDEX_MEDIA_TYPE: &str = "application/vnd.oci.image.index.v1+json";
pub const OCI_IMAGE_MANIFEST_MEDIA_TYPE: &str = "application/vnd.oci.image.manifest.v1+json";
pub const DOCKER_MANIFEST_LIST_MEDIA_TYPE: &str =
    "application/vnd.docker.distribution.manifest.list.v2+json";
pub const DOCKER_MANIFEST_MEDIA_TYPE: &str = "application/vnd.docker.distribution.manifest.v2+json";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizedArchitecture {
    pub project_architecture: &'static str,
    pub oci_architecture: &'static str,
    pub variant: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OciPlatform {
    pub os: String,
    pub architecture: String,
    pub variant: Option<String>,
    pub os_version: Option<String>,
    pub os_features: Vec<String>,
}

impl OciPlatform {
    pub fn new(os: impl Into<String>, architecture: impl Into<String>) -> Self {
        Self {
            os: os.into(),
            architecture: architecture.into(),
            variant: None,
            os_version: None,
            os_features: Vec::new(),
        }
    }

    pub fn with_variant(mut self, variant: impl Into<String>) -> Self {
        self.variant = Some(variant.into());
        self
    }

    pub fn normalized_architecture(&self) -> Option<NormalizedArchitecture> {
        let mut normalized = normalize_architecture(&self.architecture)?;
        if normalized.variant.is_none() {
            normalized.variant = self
                .variant
                .as_ref()
                .map(|variant| normalize_variant(variant));
        }
        Some(normalized)
    }

    pub fn runs_on(&self, architecture: &str) -> bool {
        normalize_architecture(architecture)
            .is_some_and(|target| self.score_for_target(&target).is_some())
    }

    fn score_for_target(&self, target: &NormalizedArchitecture) -> Option<u8> {
        if !self.os.is_empty() && !self.os.eq_ignore_ascii_case("linux") {
            return None;
        }

        let platform_arch = self.normalized_architecture()?;
        if platform_arch.project_architecture != target.project_architecture {
            return None;
        }

        match (&target.variant, &platform_arch.variant) {
            (Some(target_variant), Some(platform_variant))
                if target_variant.eq_ignore_ascii_case(platform_variant) =>
            {
                Some(3)
            }
            (None, None) => Some(3),
            (Some(_), None) | (None, Some(_)) => Some(2),
            (Some(_), Some(_)) => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OciDescriptor {
    pub media_type: Option<String>,
    pub digest: String,
    pub size: Option<u64>,
    pub urls: Vec<String>,
    pub annotations: BTreeMap<String, String>,
    pub platform: Option<OciPlatform>,
}

impl OciDescriptor {
    pub fn new(digest: impl Into<String>) -> Self {
        Self {
            media_type: None,
            digest: digest.into(),
            size: None,
            urls: Vec::new(),
            annotations: BTreeMap::new(),
            platform: None,
        }
    }

    pub fn with_platform(mut self, platform: OciPlatform) -> Self {
        self.platform = Some(platform);
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OciManifest {
    pub schema_version: u32,
    pub media_type: Option<String>,
    pub config: OciDescriptor,
    pub layers: Vec<OciDescriptor>,
    pub annotations: BTreeMap<String, String>,
}

impl OciManifest {
    pub fn new(config: OciDescriptor, layers: Vec<OciDescriptor>) -> Self {
        Self {
            schema_version: 2,
            media_type: Some(OCI_IMAGE_MANIFEST_MEDIA_TYPE.to_string()),
            config,
            layers,
            annotations: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OciImageIndex {
    pub schema_version: u32,
    pub media_type: Option<String>,
    pub manifests: Vec<OciDescriptor>,
    pub annotations: BTreeMap<String, String>,
}

impl OciImageIndex {
    pub fn new(manifests: Vec<OciDescriptor>) -> Self {
        Self {
            schema_version: 2,
            media_type: Some(OCI_IMAGE_INDEX_MEDIA_TYPE.to_string()),
            manifests,
            annotations: BTreeMap::new(),
        }
    }

    pub fn select_manifest_descriptor(&self, architecture: &str) -> Option<&OciDescriptor> {
        select_manifest_descriptor(&self.manifests, architecture)
    }
}

pub fn normalize_architecture(input: &str) -> Option<NormalizedArchitecture> {
    let input = input.trim().to_ascii_lowercase();
    if input.is_empty() {
        return None;
    }

    if let Some((project_architecture, variant)) = architecture_with_variant(&input) {
        return Some(NormalizedArchitecture {
            project_architecture,
            oci_architecture: project_to_oci_architecture(project_architecture),
            variant: Some(variant),
        });
    }

    let project_architecture = project_architecture_name(&input)?;
    Some(NormalizedArchitecture {
        project_architecture,
        oci_architecture: project_to_oci_architecture(project_architecture),
        variant: None,
    })
}

pub fn project_architecture_name(input: &str) -> Option<&'static str> {
    match input {
        "aarch64" | "arm64" | "arm64v8" | "arm64-v8" | "arm64-v8a" => Some("aarch64"),
        "amd64" | "x86_64" => Some("x86_64"),
        "386" | "i386" | "i686" | "x86" => Some("i686"),
        "arm" | "armhf" | "armel" => Some("arm"),
        "riscv64" => Some("riscv64"),
        "mips" => Some("mips"),
        "mips64" => Some("mips64"),
        "ppc64le" => Some("ppc64le"),
        _ => None,
    }
}

pub fn oci_architecture_name(input: &str) -> Option<&'static str> {
    normalize_architecture(input).map(|normalized| normalized.oci_architecture)
}

pub fn select_manifest_descriptor<'a>(
    manifests: &'a [OciDescriptor],
    architecture: &str,
) -> Option<&'a OciDescriptor> {
    let target = normalize_architecture(architecture)?;
    let mut best: Option<(u8, &OciDescriptor)> = None;
    let mut fallback_single: Option<&OciDescriptor> = None;
    let mut manifest_count = 0usize;

    for descriptor in manifests {
        if !is_manifest_media_type(descriptor.media_type.as_deref()) {
            continue;
        }
        manifest_count += 1;
        if manifest_count == 1 {
            fallback_single = Some(descriptor);
        }

        let Some(platform) = descriptor.platform.as_ref() else {
            continue;
        };
        let Some(score) = platform.score_for_target(&target) else {
            continue;
        };

        if best
            .as_ref()
            .is_none_or(|(best_score, _)| score > *best_score)
        {
            best = Some((score, descriptor));
        }
    }

    best.map(|(_, descriptor)| descriptor).or_else(|| {
        (manifest_count == 1)
            .then_some(fallback_single)
            .flatten()
            .filter(|descriptor| descriptor.platform.is_none())
    })
}

fn project_to_oci_architecture(project_architecture: &'static str) -> &'static str {
    match project_architecture {
        "aarch64" => "arm64",
        "x86_64" => "amd64",
        "i686" => "386",
        other => other,
    }
}

fn architecture_with_variant(input: &str) -> Option<(&'static str, String)> {
    match input {
        "arm64-v8a" => Some(("aarch64", "v8a".to_string())),
        "arm64-v8" | "arm64v8" => Some(("aarch64", "v8".to_string())),
        "armv8" => Some(("arm", "v8".to_string())),
        "armv7" => Some(("arm", "v7".to_string())),
        "armv6" => Some(("arm", "v6".to_string())),
        _ => input.split_once('/').and_then(|(architecture, variant)| {
            let architecture = project_architecture_name(architecture)?;
            Some((architecture, normalize_variant(variant)))
        }),
    }
}

fn normalize_variant(input: &str) -> String {
    input.trim().to_ascii_lowercase()
}

fn is_manifest_media_type(media_type: Option<&str>) -> bool {
    match media_type {
        None => true,
        Some(media_type) => matches!(
            media_type.trim().to_ascii_lowercase().as_str(),
            OCI_IMAGE_MANIFEST_MEDIA_TYPE | DOCKER_MANIFEST_MEDIA_TYPE
        ),
    }
}

pub fn blob_path(cache_dir: &Path, digest: &str) -> Result<PathBuf, String> {
    let file_name = digest
        .replace(':', "_")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect::<String>();
    if file_name.is_empty() {
        return Err("invalid empty digest".to_string());
    }
    Ok(cache_dir.join(file_name))
}

pub fn blob_url(registry_base: &str, repository: &str, digest: &str) -> String {
    let base = registry_base.trim_end_matches('/');
    let repo = repository.trim_matches('/');
    format!("{}/v2/{}/blobs/{}", base, repo, digest)
}

#[derive(Debug, Clone, Copy)]
pub struct Retry {
    pub attempts: u32,
    pub first_delay: std::time::Duration,
    pub stall: std::time::Duration,
}

pub const NETWORK_RETRY: Retry = Retry {
    attempts: 4,
    first_delay: std::time::Duration::from_secs(2),
    stall: std::time::Duration::from_secs(60),
};

pub async fn download_blob(
    url: &str,
    destination: &Path,
    expected_digest: &str,
) -> Result<(), String> {
    download_blob_with_bearer(url, destination, expected_digest, None).await
}

#[derive(Debug, serde::Deserialize)]
pub(crate) struct BearerTokenResponse {
    token: Option<String>,
    access_token: Option<String>,
}

#[derive(Debug)]
pub(crate) struct BearerChallenge {
    pub(crate) realm: String,
    pub(crate) service: Option<String>,
    pub(crate) scope: Option<String>,
}

pub(crate) async fn fetch_bearer_token(
    client: &reqwest::Client,
    challenge: &BearerChallenge,
) -> Result<String, String> {
    let mut request = client.get(&challenge.realm);
    if let Some(service) = challenge.service.as_deref() {
        request = request.query(&[("service", service)]);
    }
    if let Some(scope) = challenge.scope.as_deref() {
        request = request.query(&[("scope", scope)]);
    }

    let response = request
        .send()
        .await
        .map_err(|e| format!("fetch OCI auth token: {}", request_error(&e)))?;
    if !response.status().is_success() {
        return Err(format!(
            "fetch OCI auth token failed with HTTP {}",
            response.status()
        ));
    }
    let body: BearerTokenResponse = response
        .json()
        .await
        .map_err(|e| format!("decode OCI auth token response: {}", request_error(&e)))?;
    body.token
        .or(body.access_token)
        .ok_or_else(|| "OCI auth token response missing token field".to_string())
}

pub(crate) fn parse_bearer_challenge(header: &str) -> Option<BearerChallenge> {
    let header = header.trim();
    let (scheme, rest) = header.split_once(char::is_whitespace)?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    let mut realm = None;
    let mut service = None;
    let mut scope = None;

    let mut chars = rest.chars().peekable();
    loop {
        while chars.next_if(|c| c.is_whitespace() || *c == ',').is_some() {}
        if chars.peek().is_none() {
            break;
        }
        let mut key = String::new();
        while let Some(c) = chars.next_if(|c| *c != '=') {
            key.push(c);
        }
        chars.next()?;
        let mut value = String::new();
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
        if chars.next_if_eq(&'"').is_some() {
            loop {
                match chars.next()? {
                    '"' => break,
                    '\\' => value.push(chars.next()?),
                    c => value.push(c),
                }
            }
        } else {
            while let Some(c) = chars.next_if(|c| *c != ',') {
                value.push(c);
            }
            value = value.trim().to_string();
        }
        match key.trim() {
            "realm" => realm = Some(value),
            "service" => service = Some(value),
            "scope" => scope = Some(value),
            _ => {}
        }
    }

    Some(BearerChallenge {
        realm: realm?,
        service,
        scope,
    })
}

pub(crate) enum Failure {
    Retry(String),
    Fatal(String),
    Unauthorized(String),
}

pub(crate) fn redact_url(url: &str) -> String {
    let Ok(mut parsed) = reqwest::Url::parse(url) else {
        return url.split(['?', '#']).next().unwrap_or_default().to_string();
    };
    parsed.set_query(None);
    parsed.set_fragment(None);
    let _ = parsed.set_username("");
    let _ = parsed.set_password(None);
    parsed.to_string()
}

pub(crate) fn request_error(error: &reqwest::Error) -> String {
    let message = error.to_string();
    match error.url() {
        Some(url) => message.replace(url.as_str(), &redact_url(url.as_str())),
        None => message,
    }
}

pub(crate) fn status_failure(url: &str, response: &reqwest::Response) -> Failure {
    let status = response.status();
    let message = format!("request {} failed with HTTP {}", redact_url(url), status);
    if status == reqwest::StatusCode::UNAUTHORIZED {
        match response
            .headers()
            .get(reqwest::header::WWW_AUTHENTICATE)
            .and_then(|h| h.to_str().ok())
        {
            Some(challenge) => Failure::Unauthorized(challenge.to_string()),
            None => Failure::Fatal(message),
        }
    } else if status.is_server_error() || status == reqwest::StatusCode::TOO_MANY_REQUESTS {
        Failure::Retry(message)
    } else {
        Failure::Fatal(message)
    }
}

pub(crate) fn http_client(
    user_agent: &str,
    stall: std::time::Duration,
) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent(user_agent)
        .connect_timeout(std::time::Duration::from_secs(30))
        .read_timeout(stall)
        .build()
        .map_err(|e| format!("create HTTP client: {}", e))
}

pub(crate) async fn with_retry<T, F, Fut>(retry: Retry, mut attempt_once: F) -> Result<T, Failure>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<T, Failure>>,
{
    let mut delay = retry.first_delay;
    let mut attempt = 1;
    loop {
        match attempt_once().await {
            Err(Failure::Retry(e)) if attempt < retry.attempts => {
                crate::shared::msg_status(&format!(
                    "{}; retry {}/{} in {}s",
                    e,
                    attempt,
                    retry.attempts - 1,
                    delay.as_secs()
                ));
                tokio::time::sleep(delay).await;
                delay = (delay * 2).min(std::time::Duration::from_secs(60));
                attempt += 1;
            }
            other => return other,
        }
    }
}

pub async fn download_layer(
    url: &str,
    destination: &Path,
    expected_digest: &str,
    token: &mut Option<String>,
    retry: Retry,
) -> Result<(), String> {
    let expected_sha256 = normalize_expected_sha256(expected_digest)?;
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("create blob dir {}: {}", parent.display(), e))?;
    }
    let client = http_client("pr-cli-oci/0.1", retry.stall)?;
    let partial = partial_blob_path(destination);
    let mut refreshed = false;

    let result = loop {
        let attempt = with_retry(retry, || {
            download_to_partial(&client, url, &partial, &expected_sha256, token.as_deref())
        })
        .await;
        match attempt {
            Ok(()) => {
                break fs::rename(&partial, destination).map_err(|e| {
                    format!(
                        "rename blob {} to {}: {}",
                        partial.display(),
                        destination.display(),
                        e
                    )
                });
            }
            Err(Failure::Unauthorized(header)) if !refreshed => {
                refreshed = true;
                let Some(challenge) = parse_bearer_challenge(&header) else {
                    break Err(format!(
                        "download blob {}: unsupported challenge {}",
                        redact_url(url),
                        header
                    ));
                };
                match fetch_bearer_token(&client, &challenge).await {
                    Ok(fresh) => *token = Some(fresh),
                    Err(e) => break Err(e),
                }
            }
            Err(Failure::Unauthorized(_)) => {
                break Err(format!(
                    "download blob {} failed with HTTP 401",
                    redact_url(url)
                ));
            }
            Err(Failure::Fatal(e)) | Err(Failure::Retry(e)) => break Err(e),
        }
    };
    if result.is_err() {
        let _ = tokio::fs::remove_file(&partial).await;
    }
    result
}

pub fn partial_blob_path(destination: &Path) -> PathBuf {
    let mut name = destination
        .file_name()
        .map(|name| name.to_os_string())
        .unwrap_or_default();
    name.push(".partial");
    destination.with_file_name(name)
}

pub fn blob_matches_digest(path: &Path, expected_digest: &str) -> Result<bool, String> {
    let expected_sha256 = normalize_expected_sha256(expected_digest)?;
    let mut file =
        fs::File::open(path).map_err(|e| format!("open blob {}: {}", path.display(), e))?;
    let mut hasher = sha2::Sha256::new();
    std::io::copy(&mut file, &mut hasher)
        .map_err(|e| format!("read blob {}: {}", path.display(), e))?;
    Ok(hex_lower(&hasher.finalize()) == expected_sha256)
}

pub async fn download_blob_with_bearer(
    url: &str,
    destination: &Path,
    expected_digest: &str,
    bearer_token: Option<&str>,
) -> Result<(), String> {
    let mut token = bearer_token.map(str::to_string);
    let once = Retry {
        attempts: 1,
        ..NETWORK_RETRY
    };
    download_layer(url, destination, expected_digest, &mut token, once).await
}

async fn download_to_partial(
    client: &reqwest::Client,
    url: &str,
    partial: &Path,
    expected_sha256: &str,
    bearer_token: Option<&str>,
) -> Result<(), Failure> {
    use futures_util::StreamExt;
    use tokio::io::AsyncWriteExt;

    let shown = redact_url(url);
    let mut request = client.get(url);
    if let Some(token) = bearer_token {
        request = request.header(reqwest::header::AUTHORIZATION, format!("Bearer {}", token));
    }
    let response = request
        .send()
        .await
        .map_err(|e| Failure::Retry(format!("download blob {}: {}", shown, request_error(&e))))?;
    if !response.status().is_success() {
        return Err(status_failure(url, &response));
    }

    let fatal = |what: &str, e: std::io::Error| {
        Failure::Fatal(format!("{} blob {}: {}", what, partial.display(), e))
    };
    let mut file = tokio::fs::File::create(partial)
        .await
        .map_err(|e| fatal("create", e))?;
    let mut hasher = sha2::Sha256::new();
    let mut stream = response.bytes_stream();
    while let Some(next) = stream.next().await {
        let chunk = next.map_err(|e| {
            Failure::Retry(format!("read blob stream {}: {}", shown, request_error(&e)))
        })?;
        hasher.update(&chunk);
        file.write_all(&chunk)
            .await
            .map_err(|e| fatal("write", e))?;
    }
    file.flush().await.map_err(|e| fatal("flush", e))?;
    file.sync_all().await.map_err(|e| fatal("sync", e))?;
    let actual_sha256 = hex_lower(&hasher.finalize());
    if actual_sha256 != expected_sha256 {
        return Err(Failure::Retry(format!(
            "digest mismatch for {}: expected sha256:{}, got sha256:{}",
            shown, expected_sha256, actual_sha256
        )));
    }
    Ok(())
}

pub fn apply_layer_blob(blob_path: &Path, rootfs: &Path) -> Result<usize, String> {
    let blob = fs::File::open(blob_path)
        .map_err(|e| format!("open layer blob {}: {}", blob_path.display(), e))?;
    let reader = decompressed_reader(blob)
        .map_err(|e| format!("read layer blob {}: {}", blob_path.display(), e))?;
    apply_layer_tar_stream(reader, rootfs)
}

pub(crate) fn decompressed_reader(file: fs::File) -> Result<Box<dyn Read>, String> {
    use std::io::BufRead;
    let mut reader = std::io::BufReader::new(file);
    let magic = reader.fill_buf().map_err(|e| e.to_string())?;
    Ok(if magic.starts_with(&[0x1f, 0x8b]) {
        Box::new(flate2::read::MultiGzDecoder::new(reader))
    } else if magic.starts_with(&[0xfd, b'7', b'z', b'X', b'Z', 0x00]) {
        Box::new(xz2::read::XzDecoder::new(reader))
    } else if magic.starts_with(b"BZh") {
        return Err("bzip2 compression is not supported; use gzip or xz".to_string());
    } else if magic.starts_with(&[0x28, 0xb5, 0x2f, 0xfd]) {
        return Err("zstd compression is not supported; use gzip or xz".to_string());
    } else {
        Box::new(reader)
    })
}

fn apply_layer_tar_stream(reader: Box<dyn Read>, rootfs: &Path) -> Result<usize, String> {
    use std::collections::HashSet;

    fs::create_dir_all(rootfs).map_err(|e| format!("create rootfs {}: {}", rootfs.display(), e))?;
    let mut archive = tar::Archive::new(reader);
    archive.set_preserve_permissions(true);
    archive.set_preserve_mtime(true);
    let mut created_paths: HashSet<PathBuf> = HashSet::from([rootfs.join(L2S_DIR)]);
    let mut ignored = 0;
    let mut pending_hardlinks: Vec<(PathBuf, PathBuf)> = Vec::new();

    for entry in archive
        .entries()
        .map_err(|e| format!("read layer entries: {}", e))?
    {
        let mut entry = entry.map_err(|e| format!("read layer entry: {}", e))?;
        let entry_path = entry
            .path()
            .map_err(|e| format!("read layer entry path: {}", e))?;
        let relative_path = sanitize_layer_path(&entry_path)?;
        if relative_path.as_os_str().is_empty() {
            continue;
        }
        if in_store(&relative_path) {
            ignored += 1;
            continue;
        }

        if apply_whiteout_if_needed(rootfs, &relative_path, &created_paths, &mut ignored)? {
            continue;
        }

        if entry.header().entry_type().is_hard_link() {
            let link_name = entry
                .link_name()
                .map_err(|e| format!("read hardlink target {}: {}", relative_path.display(), e))?
                .ok_or_else(|| {
                    format!("hardlink {} missing link target", relative_path.display())
                })?;
            let link_target = sanitize_layer_path(&link_name)?;
            if link_target.as_os_str().is_empty() {
                return Err(format!(
                    "hardlink {} has empty link target",
                    relative_path.display()
                ));
            }
            pending_hardlinks.push((relative_path, link_target));
            continue;
        }

        let kind = entry.header().entry_type();
        let is_dir = kind.is_dir()
            || (!kind.is_symlink()
                && entry.header().as_ustar().is_none()
                && entry.path_bytes().ends_with(b"/"));
        if resolve_in_root(rootfs, &relative_path, false)?.starts_with(rootfs.join(L2S_DIR)) {
            ignored += 1;
            continue;
        }
        remove_if_type_differs(rootfs, &relative_path, is_dir)?;
        let within_root = entry
            .unpack_in(rootfs)
            .map_err(|e| format!("extract {}: {}", relative_path.display(), e))?;
        if !within_root {
            return Err(format!(
                "extract blocked outside rootfs: {}",
                relative_path.display()
            ));
        }
        if is_dir {
            keep_dir_writable(&rootfs.join(&relative_path))?;
        }

        created_paths.insert(rootfs.join(&relative_path));
    }

    while !pending_hardlinks.is_empty() {
        let mut remaining: Vec<(PathBuf, PathBuf)> = Vec::new();
        let mut progressed = false;

        for (relative_path, link_target) in pending_hardlinks {
            if !link_inside_root(rootfs, &relative_path, &link_target, true)? {
                remaining.push((relative_path, link_target));
                continue;
            }
            created_paths.insert(rootfs.join(&relative_path));
            progressed = true;
        }

        if !progressed {
            let (relative_path, link_target) = &remaining[0];
            return Err(format!(
                "extract {}: hardlink target missing {}",
                relative_path.display(),
                link_target.display()
            ));
        }
        pending_hardlinks = remaining;
    }

    Ok(ignored)
}

pub(crate) fn in_store(relative: &Path) -> bool {
    relative.components().next() == Some(Component::Normal(L2S_DIR.as_ref()))
}

fn store_is_directory(l2s_dir: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(l2s_dir) {
        Ok(metadata) => Ok(metadata.is_dir()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => fs::create_dir(l2s_dir)
            .map(|()| true)
            .map_err(|e| format!("create {}: {}", l2s_dir.display(), e)),
        Err(e) => Err(format!("stat {}: {}", l2s_dir.display(), e)),
    }
}

pub(crate) fn link_inside_root(
    rootfs: &Path,
    relative_path: &Path,
    link_target: &Path,
    link2symlink: bool,
) -> Result<bool, String> {
    let source = resolve_in_root(rootfs, link_target, false)
        .map_err(|e| format!("extract {}: {}", relative_path.display(), e))?;
    let Ok(source_metadata) = fs::symlink_metadata(&source) else {
        return Ok(false);
    };

    let destination = resolve_in_root(rootfs, relative_path, false)
        .map_err(|e| format!("extract {}: {}", relative_path.display(), e))?;
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("create hardlink parent {}: {}", parent.display(), e))?;
    }
    remove_path_if_exists(&destination)?;
    let l2s_dir = rootfs.join(L2S_DIR);
    if link2symlink && rootfs.is_absolute() && store_is_directory(&l2s_dir)? {
        let intermediate = match l2s_intermediate(&l2s_dir, &source, &source_metadata) {
            Some(intermediate) => Some(add_l2s_name(&intermediate)?),
            None if source_metadata.is_file() => move_into_l2s(&l2s_dir, &source)?,
            None => None,
        };
        if let Some(intermediate) = intermediate {
            std::os::unix::fs::symlink(&intermediate, &destination)
                .map_err(|e| format!("extract {}: symlink: {}", relative_path.display(), e))?;
            return Ok(true);
        }
    }
    if source_metadata.file_type().is_symlink() {
        let target = fs::read_link(&source)
            .map_err(|e| format!("read symlink {}: {}", source.display(), e))?;
        std::os::unix::fs::symlink(&target, &destination)
            .map_err(|e| format!("extract {}: symlink: {}", relative_path.display(), e))?;
        return Ok(true);
    }
    if let Err(err) = fs::hard_link(&source, &destination) {
        let fallback_allowed = matches!(
            err.kind(),
            std::io::ErrorKind::PermissionDenied
                | std::io::ErrorKind::CrossesDevices
                | std::io::ErrorKind::Unsupported
        );
        if !fallback_allowed {
            return Err(format!(
                "extract {}: create hardlink to {}: {}",
                relative_path.display(),
                link_target.display(),
                err
            ));
        }

        fs::copy(&source, &destination).map_err(|copy_err| {
            format!(
                "extract {}: copy fallback for hardlink {} failed: {}",
                relative_path.display(),
                link_target.display(),
                copy_err
            )
        })?;
        let _ = fs::set_permissions(&destination, source_metadata.permissions());
    }
    Ok(true)
}

const L2S_DIR: &str = ".l2s";
const L2S_PREFIX: &str = ".l2s.";

fn l2s_intermediate(l2s_dir: &Path, source: &Path, metadata: &fs::Metadata) -> Option<PathBuf> {
    if !metadata.file_type().is_symlink() {
        return None;
    }
    let intermediate = fs::read_link(source).ok()?;
    let name = intermediate.file_name()?.to_str()?;
    if intermediate.parent() != Some(l2s_dir) || !name.starts_with(L2S_PREFIX) {
        return None;
    }
    if !fs::symlink_metadata(&intermediate)
        .ok()?
        .file_type()
        .is_symlink()
    {
        return None;
    }
    let data = fs::read_link(&intermediate).ok()?;
    let data_name = data.file_name()?.to_str()?;
    let count = data_name.strip_prefix(name)?.strip_prefix('.')?;
    let counted = count.len() == 4 && count.bytes().all(|b| b.is_ascii_digit());
    let is_file = fs::symlink_metadata(&data).ok()?.is_file();
    (data.parent() == Some(l2s_dir) && counted && is_file).then_some(intermediate)
}

fn add_l2s_name(intermediate: &Path) -> Result<PathBuf, String> {
    let failed = |e: std::io::Error| format!("link {}: {}", intermediate.display(), e);
    use std::os::unix::ffi::OsStrExt;
    let data = fs::read_link(intermediate).map_err(failed)?;
    let bytes = data.as_os_str().as_bytes();
    let (stem, count) = bytes.split_at(bytes.len() - 4);
    let count: u32 = std::str::from_utf8(count)
        .ok()
        .and_then(|count| count.parse().ok())
        .ok_or_else(|| format!("link {}: bad count", intermediate.display()))?;
    if count >= 9999 {
        return Err(format!("link {}: too many links", intermediate.display()));
    }
    let mut counted = std::ffi::OsStr::from_bytes(stem).to_os_string();
    counted.push(format!("{:04}", count + 1));
    let counted = PathBuf::from(counted);
    rename_noreplace(&data, &counted).map_err(failed)?;
    if let Err(e) = repoint_l2s(intermediate, &counted) {
        let _ = rename_noreplace(&counted, &data);
        return Err(failed(e));
    }
    Ok(intermediate.to_path_buf())
}

fn repoint_l2s(intermediate: &Path, target: &Path) -> std::io::Result<()> {
    let mut temporary = intermediate.as_os_str().to_os_string();
    temporary.push(".new");
    let temporary = PathBuf::from(temporary);
    if let Err(e) = std::os::unix::fs::symlink(target, &temporary) {
        if e.kind() != std::io::ErrorKind::AlreadyExists {
            return Err(e);
        }
        fs::remove_file(&temporary)?;
        std::os::unix::fs::symlink(target, &temporary)?;
    }
    fs::rename(&temporary, intermediate).inspect_err(|_| {
        let _ = fs::remove_file(&temporary);
    })
}

fn move_into_l2s(l2s_dir: &Path, source: &Path) -> Result<Option<PathBuf>, String> {
    let failed = |e: std::io::Error| format!("link {}: {}", source.display(), e);
    let Some(name) = source.file_name() else {
        return Ok(None);
    };
    fs::create_dir_all(l2s_dir).map_err(failed)?;
    for n in 1..=9999 {
        let mut file = std::ffi::OsString::from(L2S_PREFIX);
        file.push(name);
        file.push(format!("{:04}", n));
        let intermediate = l2s_dir.join(file);
        let mut data = intermediate.clone().into_os_string();
        data.push(".0002");
        let data = PathBuf::from(data);
        match std::os::unix::fs::symlink(&data, &intermediate) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(failed(e)),
        }
        if let Err(e) = rename_noreplace(source, &data) {
            let _ = fs::remove_file(&intermediate);
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                continue;
            }
            return Err(failed(e));
        }
        if let Err(e) = std::os::unix::fs::symlink(&intermediate, source) {
            if rename_noreplace(&data, source).is_ok() {
                let _ = fs::remove_file(&intermediate);
            }
            return Err(failed(e));
        }
        return Ok(Some(intermediate));
    }
    Ok(None)
}

fn rename_noreplace(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let c_path = |path: &Path| {
        std::ffi::CString::new(path.as_os_str().as_bytes())
            .map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))
    };
    let (from, to) = (c_path(from)?, c_path(to)?);
    let ret = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            from.as_ptr(),
            libc::AT_FDCWD,
            to.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if ret < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

pub(crate) fn keep_dir_writable(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let meta = fs::symlink_metadata(path).map_err(|e| format!("stat {}: {}", path.display(), e))?;
    let mode = meta.permissions().mode();
    if meta.is_dir() && mode & 0o700 != 0o700 {
        fs::set_permissions(path, fs::Permissions::from_mode(mode | 0o700))
            .map_err(|e| format!("chmod {}: {}", path.display(), e))?;
    }
    Ok(())
}

pub(crate) fn resolve_in_root(
    rootfs: &Path,
    relative: &Path,
    follow_last: bool,
) -> Result<PathBuf, String> {
    let mut pending: Vec<std::ffi::OsString> = Vec::new();
    push_components(&mut pending, relative);
    let mut resolved = PathBuf::new();
    let mut links = 0;
    while let Some(part) = pending.pop() {
        if part == ".." {
            resolved.pop();
            continue;
        }
        let candidate = resolved.join(&part);
        if pending.is_empty() && !follow_last {
            resolved = candidate;
            break;
        }
        let host = rootfs.join(&candidate);
        match fs::symlink_metadata(&host) {
            Ok(meta) if meta.file_type().is_symlink() => {
                links += 1;
                if links > 40 {
                    return Err(format!("too many symlinks in {}", relative.display()));
                }
                let mut target = fs::read_link(&host)
                    .map_err(|e| format!("read symlink {}: {}", host.display(), e))?;
                if target.is_absolute() {
                    resolved = PathBuf::new();
                    if let Some(inside) = path_under_root(rootfs, &target) {
                        target = inside;
                    }
                }
                push_components(&mut pending, &target);
            }
            Ok(_) => resolved = candidate,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => resolved = candidate,
            Err(e) => return Err(format!("stat {}: {}", host.display(), e)),
        }
    }
    Ok(rootfs.join(resolved))
}

fn path_under_root(rootfs: &Path, target: &Path) -> Option<PathBuf> {
    std::iter::once(rootfs.to_path_buf())
        .chain(crate::shared::path_alias(rootfs))
        .find_map(|root| target.strip_prefix(root).ok().map(Path::to_path_buf))
}

fn push_components(pending: &mut Vec<std::ffi::OsString>, path: &Path) {
    for component in path.components().rev() {
        match component {
            Component::Normal(part) => pending.push(part.to_os_string()),
            Component::ParentDir => pending.push("..".into()),
            Component::Prefix(_) | Component::RootDir | Component::CurDir => {}
        }
    }
}

pub(crate) fn sanitize_layer_path(path: &Path) -> Result<PathBuf, String> {
    let mut cleaned = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(_) | Component::RootDir => {}
            Component::CurDir => {}
            Component::ParentDir => return Err(format!("unsafe layer path {}", path.display())),
            Component::Normal(part) => cleaned.push(part),
        }
    }
    Ok(cleaned)
}

fn remove_if_type_differs(
    rootfs: &Path,
    relative_path: &Path,
    entry_is_dir: bool,
) -> Result<(), String> {
    let (Some(parent), Some(name)) = (relative_path.parent(), relative_path.file_name()) else {
        return Ok(());
    };
    let path = resolve_in_root(rootfs, parent, true)?.join(name);
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("stat {}: {}", path.display(), e)),
    };
    if metadata.is_dir() == entry_is_dir {
        return Ok(());
    }
    remove_path_if_exists(&path)
}

fn apply_whiteout_if_needed(
    rootfs: &Path,
    relative_path: &Path,
    protected_paths: &std::collections::HashSet<PathBuf>,
    ignored: &mut usize,
) -> Result<bool, String> {
    let Some(file_name) = relative_path.file_name().and_then(|s| s.to_str()) else {
        return Ok(false);
    };
    let Some(target_name) = file_name.strip_prefix(".wh.") else {
        return Ok(false);
    };

    let parent = relative_path.parent().unwrap_or_else(|| Path::new(""));
    let parent_dir = rootfs.join(parent);
    if has_symlink_ancestor(rootfs, parent)? {
        return Ok(true);
    }
    if file_name == ".wh..wh..opq" {
        remove_directory_children(&parent_dir, protected_paths)?;
        return Ok(true);
    }

    if target_name.starts_with(".wh.") {
        return Ok(true);
    }
    if matches!(target_name, "" | "." | "..") {
        crate::shared::msg_warning(&format!(
            "ignoring whiteout with invalid target: {}",
            relative_path.display()
        ));
        return Ok(true);
    }
    if in_store(&parent.join(target_name)) {
        *ignored += 1;
        return Ok(true);
    }

    fn has_symlink_ancestor(rootfs: &Path, relative_path: &Path) -> Result<bool, String> {
        let mut current = rootfs.to_path_buf();
        for component in relative_path.components() {
            if let Component::Normal(part) = component {
                current.push(part);
                match fs::symlink_metadata(&current) {
                    Ok(metadata) if metadata.file_type().is_symlink() => return Ok(true),
                    Ok(_) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
                    Err(e) => return Err(format!("stat {}: {}", current.display(), e)),
                }
            }
        }
        Ok(false)
    }
    let target_path = rootfs.join(parent).join(target_name);
    remove_path_if_exists_with_protection(&target_path, protected_paths)?;
    Ok(true)
}

fn remove_directory_children(
    dir: &Path,
    protected_paths: &std::collections::HashSet<PathBuf>,
) -> Result<(), String> {
    let metadata = match fs::symlink_metadata(dir) {
        Ok(metadata) => metadata,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("stat dir {}: {}", dir.display(), e)),
    };
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Ok(());
    }

    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("read dir {}: {}", dir.display(), e)),
    };
    for entry in entries {
        let entry = entry.map_err(|e| format!("read dir entry {}: {}", dir.display(), e))?;
        let entry_path = entry.path();
        remove_path_if_exists_with_protection(&entry_path, protected_paths)?;
    }
    Ok(())
}

fn remove_path_if_exists(path: &Path) -> Result<(), String> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("stat {}: {}", path.display(), e)),
    };
    if metadata.is_dir() {
        fs::remove_dir_all(path).map_err(|e| format!("remove dir {}: {}", path.display(), e))?;
    } else {
        fs::remove_file(path).map_err(|e| format!("remove file {}: {}", path.display(), e))?;
    }
    Ok(())
}

fn remove_path_if_exists_with_protection(
    path: &Path,
    protected_paths: &std::collections::HashSet<PathBuf>,
) -> Result<(), String> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("stat {}: {}", path.display(), e)),
    };
    if protected_paths.iter().any(|protected| protected == path) {
        return Ok(());
    }

    let has_protected_descendants = protected_paths
        .iter()
        .any(|protected| protected.starts_with(path));
    if !has_protected_descendants {
        return remove_path_if_exists(path);
    }

    if !metadata.is_dir() {
        return Ok(());
    }

    let entries = fs::read_dir(path).map_err(|e| format!("read dir {}: {}", path.display(), e))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("read dir entry {}: {}", path.display(), e))?;
        remove_path_if_exists_with_protection(&entry.path(), protected_paths)?;
    }
    Ok(())
}

pub(crate) fn bytes_match_digest(bytes: &[u8], expected_digest: &str) -> Result<bool, String> {
    let expected_sha256 = normalize_expected_sha256(expected_digest)?;
    Ok(hex_lower(&sha2::Sha256::digest(bytes)) == expected_sha256)
}

pub(crate) fn normalize_expected_sha256(digest: &str) -> Result<String, String> {
    let Some((algorithm, hex)) = digest.split_once(':') else {
        return Err(format!("invalid digest format: {}", digest));
    };
    if !algorithm.eq_ignore_ascii_case("sha256") {
        return Err(format!("unsupported digest algorithm: {}", algorithm));
    }
    if hex.len() != 64 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("invalid sha256 digest: {}", digest));
    }
    Ok(hex.to_ascii_lowercase())
}

fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_tmp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let path = std::env::temp_dir().join(format!("pr-cli-{}-{}", label, nanos));
        fs::create_dir_all(&path).expect("create temp dir");
        path
    }

    fn write_layer_tar(path: &Path, entries: &[(&str, Option<&[u8]>)]) {
        let file = fs::File::create(path).expect("create tar");
        let mut builder = tar::Builder::new(file);

        for (entry_path, content) in entries {
            let mut header = tar::Header::new_gnu();
            if let Some(content) = content {
                header.set_entry_type(tar::EntryType::Regular);
                header.set_mode(0o644);
                header.set_size(content.len() as u64);
                header.set_cksum();
                builder
                    .append_data(&mut header, *entry_path, *content)
                    .expect("append file");
            } else {
                header.set_entry_type(tar::EntryType::Regular);
                header.set_mode(0o000);
                header.set_size(0);
                header.set_cksum();
                builder
                    .append_data(&mut header, *entry_path, std::io::empty())
                    .expect("append whiteout");
            }
        }
        builder.finish().expect("finish tar");
    }

    fn write_layer_tar_with_hardlink_before_target(path: &Path) {
        let file = fs::File::create(path).expect("create tar");
        let mut builder = tar::Builder::new(file);

        let mut hardlink = tar::Header::new_gnu();
        hardlink.set_entry_type(tar::EntryType::Link);
        hardlink.set_mode(0o755);
        hardlink.set_size(0);
        hardlink.set_cksum();
        builder
            .append_link(&mut hardlink, "usr/bin/perl5.38.2", "usr/bin/perl")
            .expect("append hardlink");

        let mut target = tar::Header::new_gnu();
        let content = b"#!/bin/sh\nexit 0\n";
        target.set_entry_type(tar::EntryType::Regular);
        target.set_mode(0o755);
        target.set_size(content.len() as u64);
        target.set_cksum();
        builder
            .append_data(&mut target, "usr/bin/perl", &content[..])
            .expect("append target file");

        builder.finish().expect("finish tar");
    }

    fn write_gzip_layer_tar(path: &Path, entries: &[(&str, Option<&[u8]>)]) {
        let file = fs::File::create(path).expect("create gz");
        let encoder = flate2::write::GzEncoder::new(file, flate2::Compression::default());
        let mut builder = tar::Builder::new(encoder);

        for (entry_path, content) in entries {
            let mut header = tar::Header::new_gnu();
            if let Some(content) = content {
                header.set_entry_type(tar::EntryType::Regular);
                header.set_mode(0o644);
                header.set_size(content.len() as u64);
                header.set_cksum();
                builder
                    .append_data(&mut header, *entry_path, *content)
                    .expect("append file");
            } else {
                header.set_entry_type(tar::EntryType::Regular);
                header.set_mode(0o000);
                header.set_size(0);
                header.set_cksum();
                builder
                    .append_data(&mut header, *entry_path, std::io::empty())
                    .expect("append whiteout");
            }
        }
        let encoder = builder.into_inner().expect("finish tar");
        let _ = encoder.finish().expect("finish gzip");
    }

    type TypedEntry<'a> = (&'a str, tar::EntryType, Option<&'a str>);

    fn write_typed_layer(path: &Path, entries: &[TypedEntry]) {
        let file = fs::File::create(path).expect("create tar");
        let mut builder = tar::Builder::new(file);
        for (entry_path, kind, link) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(*kind);
            header.set_mode(if kind.is_dir() { 0o755 } else { 0o644 });
            header.set_size(0);
            header.set_cksum();
            match link {
                Some(target) => builder
                    .append_link(&mut header, *entry_path, *target)
                    .expect("append link"),
                None => builder
                    .append_data(&mut header, *entry_path, std::io::empty())
                    .expect("append entry"),
            }
        }
        builder.finish().expect("finish tar");
    }

    fn apply_two(first: &[TypedEntry], second: &[TypedEntry], label: &str) -> (PathBuf, PathBuf) {
        let tmp = unique_tmp_dir(label);
        let rootfs = tmp.join("rootfs");
        let one = tmp.join("one.tar");
        let two = tmp.join("two.tar");
        write_typed_layer(&one, first);
        write_typed_layer(&two, second);
        apply_layer_blob(&one, &rootfs).expect("apply first layer");
        apply_layer_blob(&two, &rootfs).expect("apply second layer");
        (tmp, rootfs)
    }

    #[test]
    fn a_later_layer_can_turn_a_directory_into_a_symlink() {
        let (tmp, rootfs) = apply_two(
            &[
                ("d/", tar::EntryType::Directory, None),
                ("d/inner", tar::EntryType::Regular, None),
            ],
            &[("d", tar::EntryType::Symlink, Some("elsewhere"))],
            "oci-dir-to-symlink",
        );
        let meta = fs::symlink_metadata(rootfs.join("d")).expect("stat d");
        assert!(meta.file_type().is_symlink());
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn a_later_layer_can_turn_a_file_into_a_directory() {
        let (tmp, rootfs) = apply_two(
            &[("d", tar::EntryType::Regular, None)],
            &[
                ("d/", tar::EntryType::Directory, None),
                ("d/inner", tar::EntryType::Regular, None),
            ],
            "oci-file-to-dir",
        );
        assert!(rootfs.join("d").is_dir());
        assert!(rootfs.join("d/inner").is_file());
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn a_later_layer_can_turn_a_symlink_into_a_directory() {
        let (tmp, rootfs) = apply_two(
            &[
                ("real/", tar::EntryType::Directory, None),
                ("d", tar::EntryType::Symlink, Some("real")),
            ],
            &[
                ("d/", tar::EntryType::Directory, None),
                ("d/inner", tar::EntryType::Regular, None),
            ],
            "oci-symlink-to-dir",
        );
        let meta = fs::symlink_metadata(rootfs.join("d")).expect("stat d");
        assert!(meta.is_dir());
        assert!(rootfs.join("d/inner").is_file());
        assert!(!rootfs.join("real/inner").exists());
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn a_directory_over_a_directory_still_merges() {
        let (tmp, rootfs) = apply_two(
            &[
                ("d/", tar::EntryType::Directory, None),
                ("d/old", tar::EntryType::Regular, None),
            ],
            &[("d/", tar::EntryType::Directory, None)],
            "oci-dir-merge",
        );
        assert!(rootfs.join("d/old").is_file());
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn whiteout_names_dot_and_dotdot_remove_nothing() {
        let tmp = unique_tmp_dir("oci-whiteout-dots");
        let rootfs = tmp.join("rootfs");
        let one = tmp.join("one.tar");
        let two = tmp.join("two.tar");
        write_layer_tar(&one, &[("keep/file", Some(b"x"))]);
        write_layer_tar(&two, &[("keep/.wh..", None), (".wh...", None)]);
        apply_layer_blob(&one, &rootfs).expect("apply first layer");
        apply_layer_blob(&two, &rootfs).expect("apply second layer");
        assert!(rootfs.join("keep/file").is_file());
        assert!(rootfs.is_dir());
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn aufs_metadata_names_are_not_whiteouts() {
        let tmp = unique_tmp_dir("oci-whiteout-aufs");
        let rootfs = tmp.join("rootfs");
        fs::create_dir_all(&rootfs).expect("mkdir rootfs");
        fs::write(rootfs.join("plnk"), b"x").expect("seed plnk");
        let layer = tmp.join("layer.tar");
        write_layer_tar(&layer, &[(".wh..wh.plnk", None)]);
        apply_layer_blob(&layer, &rootfs).expect("apply layer");
        assert!(rootfs.join("plnk").is_file());
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn a_multi_member_gzip_layer_is_applied_whole() {
        use std::io::Write;
        let mut tar_bytes = Vec::new();
        {
            let mut builder = tar::Builder::new(&mut tar_bytes);
            for (name, body) in [("first", b"one"), ("second", b"two")] {
                let mut header = tar::Header::new_gnu();
                header.set_entry_type(tar::EntryType::Regular);
                header.set_mode(0o644);
                header.set_size(body.len() as u64);
                header.set_cksum();
                builder
                    .append_data(&mut header, name, &body[..])
                    .expect("append file");
            }
            builder.finish().expect("finish tar");
        }
        let split = 1024;
        let tmp = unique_tmp_dir("oci-multi-gzip");
        let layer = tmp.join("layer.tar.gz");
        let mut out = fs::File::create(&layer).expect("create gz");
        for part in [&tar_bytes[..split], &tar_bytes[split..]] {
            let mut encoder =
                flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
            encoder.write_all(part).expect("compress");
            out.write_all(&encoder.finish().expect("finish member"))
                .expect("write member");
        }
        drop(out);
        let rootfs = tmp.join("rootfs");
        apply_layer_blob(&layer, &rootfs).expect("apply layer");
        assert_eq!(fs::read(rootfs.join("first")).expect("first"), b"one");
        assert_eq!(fs::read(rootfs.join("second")).expect("second"), b"two");
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn a_layer_cannot_remove_the_store_through_an_alias() {
        let tmp = unique_tmp_dir("oci-store-alias");
        let rootfs = tmp.join("rootfs");
        let one = tmp.join("one.tar");
        let two = tmp.join("two.tar");
        write_layer_tar_with_links(
            &one,
            Some(("usr/bin/a", b"data")),
            &[("usr/bin/b", "usr/bin/a", true)],
        );
        write_typed_layer(
            &two,
            &[
                ("s", tar::EntryType::Symlink, Some(".")),
                ("s/.l2s", tar::EntryType::Regular, None),
            ],
        );
        apply_layer_blob(&one, &rootfs).expect("apply first layer");
        apply_layer_blob(&two, &rootfs).expect("apply second layer");
        assert!(fs::symlink_metadata(rootfs.join(".l2s"))
            .expect("stat store")
            .is_dir());
        assert_eq!(fs::read(rootfs.join("usr/bin/a")).expect("a"), b"data");
        assert_eq!(fs::read(rootfs.join("usr/bin/b")).expect("b"), b"data");
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn an_old_format_directory_name_merges_into_an_existing_directory() {
        let tmp = unique_tmp_dir("oci-old-format-dir");
        let rootfs = tmp.join("rootfs");
        fs::create_dir_all(rootfs.join("d")).expect("mkdir d");
        fs::write(rootfs.join("d/old"), b"x").expect("seed");
        let layer = tmp.join("layer.tar");
        let mut builder = tar::Builder::new(fs::File::create(&layer).expect("create tar"));
        let mut header = tar::Header::new_old();
        header.set_entry_type(tar::EntryType::Regular);
        header.set_mode(0o755);
        header.set_size(0);
        header.set_cksum();
        builder
            .append_data(&mut header, "d/", std::io::empty())
            .expect("append");
        builder.finish().expect("finish tar");
        apply_layer_blob(&layer, &rootfs).expect("apply layer");
        assert!(rootfs.join("d/old").is_file());
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn normalizes_common_architecture_aliases() {
        let arm64 = normalize_architecture("arm64").expect("expected normalized arch");
        assert_eq!(arm64.project_architecture, "aarch64");
        assert_eq!(arm64.oci_architecture, "arm64");

        let amd64 = normalize_architecture("amd64").expect("expected normalized arch");
        assert_eq!(amd64.project_architecture, "x86_64");
        assert_eq!(amd64.oci_architecture, "amd64");

        let armv7 = normalize_architecture("arm/v7").expect("expected normalized arch");
        assert_eq!(armv7.project_architecture, "arm");
        assert_eq!(armv7.oci_architecture, "arm");
        assert_eq!(armv7.variant.as_deref(), Some("v7"));
    }

    #[test]
    fn selects_matching_manifest_for_arm64() {
        let index = OciImageIndex::new(vec![
            OciDescriptor::new("sha256:aaa").with_platform(OciPlatform::new("linux", "amd64")),
            OciDescriptor::new("sha256:bbb").with_platform(OciPlatform::new("linux", "arm64")),
        ]);

        let selected = index
            .select_manifest_descriptor("aarch64")
            .expect("expected matching descriptor");
        assert_eq!(selected.digest, "sha256:bbb");
    }

    #[test]
    fn prefers_exact_variant_match_when_available() {
        let manifests = vec![
            OciDescriptor::new("sha256:aaa")
                .with_platform(OciPlatform::new("linux", "arm").with_variant("v6")),
            OciDescriptor::new("sha256:bbb")
                .with_platform(OciPlatform::new("linux", "arm").with_variant("v7")),
        ];

        let selected =
            select_manifest_descriptor(&manifests, "arm/v7").expect("expected matching descriptor");
        assert_eq!(selected.digest, "sha256:bbb");
    }

    #[test]
    fn rejects_explicit_variant_mismatch() {
        let manifests = vec![OciDescriptor::new("sha256:aaa")
            .with_platform(OciPlatform::new("linux", "arm").with_variant("v6"))];

        let selected = select_manifest_descriptor(&manifests, "arm/v7");
        assert!(selected.is_none());
    }

    #[test]
    fn ignores_non_linux_platforms() {
        let manifests = vec![
            OciDescriptor::new("sha256:aaa").with_platform(OciPlatform::new("windows", "amd64")),
            OciDescriptor::new("sha256:bbb").with_platform(OciPlatform::new("linux", "amd64")),
        ];

        let selected =
            select_manifest_descriptor(&manifests, "x86_64").expect("expected linux descriptor");
        assert_eq!(selected.digest, "sha256:bbb");
    }

    #[test]
    fn exposes_oci_architecture_name_for_outbound_requests() {
        assert_eq!(oci_architecture_name("aarch64"), Some("arm64"));
        assert_eq!(oci_architecture_name("x86_64"), Some("amd64"));
    }

    #[test]
    fn supports_docker_manifest_media_type() {
        let manifests = vec![
            OciDescriptor::new("sha256:aaa").with_platform(OciPlatform::new("linux", "amd64")),
            OciDescriptor {
                media_type: Some(DOCKER_MANIFEST_MEDIA_TYPE.to_string()),
                digest: "sha256:bbb".to_string(),
                size: None,
                urls: Vec::new(),
                annotations: BTreeMap::new(),
                platform: Some(OciPlatform::new("linux", "arm64")),
            },
        ];

        let selected = select_manifest_descriptor(&manifests, "aarch64")
            .expect("expected docker manifest descriptor");
        assert_eq!(selected.digest, "sha256:bbb");
    }

    #[test]
    fn falls_back_to_first_manifest_when_platform_is_missing() {
        let manifests = vec![
            OciDescriptor {
                media_type: Some(OCI_IMAGE_MANIFEST_MEDIA_TYPE.to_string()),
                digest: "sha256:aaa".to_string(),
                size: None,
                urls: Vec::new(),
                annotations: BTreeMap::new(),
                platform: None,
            },
            OciDescriptor {
                media_type: Some(OCI_IMAGE_INDEX_MEDIA_TYPE.to_string()),
                digest: "sha256:index".to_string(),
                size: None,
                urls: Vec::new(),
                annotations: BTreeMap::new(),
                platform: None,
            },
        ];

        let selected = select_manifest_descriptor(&manifests, "aarch64")
            .expect("expected fallback manifest descriptor");
        assert_eq!(selected.digest, "sha256:aaa");
    }

    #[test]
    fn does_not_guess_when_multiple_manifests_lack_platform_data() {
        let manifests = vec![
            OciDescriptor {
                media_type: Some(OCI_IMAGE_MANIFEST_MEDIA_TYPE.to_string()),
                digest: "sha256:aaa".to_string(),
                size: None,
                urls: Vec::new(),
                annotations: BTreeMap::new(),
                platform: None,
            },
            OciDescriptor {
                media_type: Some(OCI_IMAGE_MANIFEST_MEDIA_TYPE.to_string()),
                digest: "sha256:bbb".to_string(),
                size: None,
                urls: Vec::new(),
                annotations: BTreeMap::new(),
                platform: None,
            },
        ];

        let selected = select_manifest_descriptor(&manifests, "aarch64");
        assert!(selected.is_none());
    }

    #[test]
    fn does_not_fallback_to_single_explicit_mismatch_platform() {
        let manifests = vec![OciDescriptor {
            media_type: Some(OCI_IMAGE_MANIFEST_MEDIA_TYPE.to_string()),
            digest: "sha256:aaa".to_string(),
            size: None,
            urls: Vec::new(),
            annotations: BTreeMap::new(),
            platform: Some(OciPlatform::new("linux", "amd64")),
        }];

        let selected = select_manifest_descriptor(&manifests, "aarch64");
        assert!(selected.is_none());
    }

    #[test]
    fn applies_whiteout_for_regular_file() {
        let tmp = unique_tmp_dir("oci-whiteout-file");
        let rootfs = tmp.join("rootfs");
        fs::create_dir_all(rootfs.join("etc")).expect("mkdir rootfs");
        fs::write(rootfs.join("etc/obsolete.conf"), b"old").expect("seed old file");

        let layer = tmp.join("layer.tar");
        write_layer_tar(
            &layer,
            &[
                ("etc/.wh.obsolete.conf", None),
                ("etc/new.conf", Some(b"new")),
            ],
        );
        apply_layer_blob(&layer, &rootfs).expect("apply layer");

        assert!(!rootfs.join("etc/obsolete.conf").exists());
        assert_eq!(
            fs::read(rootfs.join("etc/new.conf")).expect("read new file"),
            b"new"
        );
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn applies_layer_with_hardlink_declared_before_target() {
        let tmp = unique_tmp_dir("oci-hardlink-before-target");
        let layer = tmp.join("layer.tar");
        let rootfs = tmp.join("rootfs");
        fs::create_dir_all(&rootfs).expect("create rootfs");
        write_layer_tar_with_hardlink_before_target(&layer);

        apply_layer_blob(&layer, &rootfs).expect("apply layer blob");

        let target = fs::read(rootfs.join("usr/bin/perl")).expect("read target");
        let hardlink = fs::read(rootfs.join("usr/bin/perl5.38.2")).expect("read hardlink");
        assert_eq!(target, hardlink);

        let _ = fs::remove_dir_all(tmp);
    }

    fn write_layer_tar_with_hardlink(path: &Path, link: &str, target: &str, target_file: bool) {
        let file = fs::File::create(path).expect("create tar");
        let mut builder = tar::Builder::new(file);
        if target_file {
            let content = b"payload";
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(tar::EntryType::Regular);
            header.set_mode(0o644);
            header.set_size(content.len() as u64);
            header.set_cksum();
            builder
                .append_data(&mut header, target, &content[..])
                .expect("append target");
        }
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Link);
        header.set_size(0);
        header.set_cksum();
        builder
            .append_link(&mut header, link, target)
            .expect("append hardlink");
        builder.finish().expect("finish tar");
    }

    fn write_layer_tar_with_read_only_dir(path: &Path, dir: &str, file: Option<&str>) {
        let out = fs::File::create(path).expect("create tar");
        let mut builder = tar::Builder::new(out);
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Directory);
        header.set_mode(0o555);
        header.set_size(0);
        header.set_cksum();
        builder
            .append_data(&mut header, dir, std::io::empty())
            .expect("append dir");
        if let Some(file) = file {
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(tar::EntryType::Regular);
            header.set_mode(0o644);
            header.set_size(2);
            header.set_cksum();
            builder
                .append_data(&mut header, file, &b"ok"[..])
                .expect("append file");
        }
        builder.finish().expect("finish tar");
    }

    #[test]
    fn layer_writes_into_a_read_only_directory_it_creates() {
        let tmp = unique_tmp_dir("oci-read-only-dir");
        let rootfs = tmp.join("rootfs");
        let layer = tmp.join("layer.tar");
        write_layer_tar_with_read_only_dir(&layer, "etc/ro/", Some("etc/ro/f"));

        apply_layer_blob(&layer, &rootfs).expect("apply layer");

        assert_eq!(fs::read(rootfs.join("etc/ro/f")).expect("read"), b"ok");
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn later_layer_writes_into_a_read_only_directory_of_an_earlier_one() {
        let tmp = unique_tmp_dir("oci-read-only-dir-two-layers");
        let rootfs = tmp.join("rootfs");
        let first = tmp.join("first.tar");
        let second = tmp.join("second.tar");
        write_layer_tar_with_read_only_dir(&first, "etc/ro/", None);
        write_layer_tar(&second, &[("etc/ro/f", Some(b"ok"))]);

        apply_layer_blob(&first, &rootfs).expect("apply first layer");
        apply_layer_blob(&second, &rootfs).expect("apply second layer");

        assert_eq!(fs::read(rootfs.join("etc/ro/f")).expect("read"), b"ok");
        let _ = fs::remove_dir_all(&tmp);
    }

    fn write_layer_tar_with_links(
        path: &Path,
        file: Option<(&str, &[u8])>,
        links: &[(&str, &str, bool)],
    ) {
        let out = fs::File::create(path).expect("create tar");
        let mut builder = tar::Builder::new(out);
        if let Some((name, content)) = file {
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(tar::EntryType::Regular);
            header.set_mode(0o755);
            header.set_size(content.len() as u64);
            header.set_cksum();
            builder
                .append_data(&mut header, name, content)
                .expect("append file");
        }
        for (name, target, hard) in links {
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(if *hard {
                tar::EntryType::Link
            } else {
                tar::EntryType::Symlink
            });
            header.set_size(0);
            header.set_cksum();
            builder
                .append_link(&mut header, name, target)
                .expect("append link");
        }
        builder.finish().expect("finish tar");
    }

    fn regular_files_under(dir: &Path) -> usize {
        fs::read_dir(dir)
            .expect("read dir")
            .map(|entry| entry.expect("entry").path())
            .map(|path| {
                let meta = fs::symlink_metadata(&path).expect("metadata");
                if meta.is_dir() {
                    regular_files_under(&path)
                } else {
                    usize::from(meta.is_file())
                }
            })
            .sum()
    }

    #[test]
    fn hardlinks_are_stored_once_in_the_link2symlink_layout() {
        let tmp = unique_tmp_dir("oci-hardlink-l2s");
        let rootfs = tmp.join("rootfs");
        let layer = tmp.join("layer.tar");
        write_layer_tar_with_links(
            &layer,
            Some(("usr/bin/coreutils", b"multi-call")),
            &[
                ("usr/bin/ls", "usr/bin/coreutils", true),
                ("usr/bin/cat", "usr/bin/ls", true),
            ],
        );

        apply_layer_blob(&layer, &rootfs).expect("apply layer");

        let intermediate = rootfs.join(".l2s/.l2s.coreutils0001");
        let data = rootfs.join(".l2s/.l2s.coreutils0001.0003");
        assert_eq!(fs::read(&data).expect("read data"), b"multi-call");
        assert_eq!(fs::read_link(&intermediate).expect("intermediate"), data);
        for name in ["usr/bin/coreutils", "usr/bin/ls", "usr/bin/cat"] {
            assert_eq!(
                fs::read_link(rootfs.join(name)).expect(name),
                intermediate,
                "{}",
                name
            );
            assert_eq!(
                fs::read(rootfs.join(name)).expect(name),
                b"multi-call",
                "{}",
                name
            );
        }
        assert_eq!(regular_files_under(&rootfs), 1);
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn a_layer_cannot_replace_the_store_with_a_symlink() {
        let tmp = unique_tmp_dir("oci-l2s-symlink");
        let rootfs = tmp.join("rootfs");
        let outside = tmp.join("outside");
        fs::create_dir_all(rootfs.join(".l2s")).expect("mkdir .l2s");
        fs::create_dir_all(&outside).expect("mkdir outside");
        let layer = tmp.join("layer.tar");
        let mut builder = tar::Builder::new(fs::File::create(&layer).expect("create tar"));
        let mut whiteout = tar::Header::new_gnu();
        whiteout.set_entry_type(tar::EntryType::Regular);
        whiteout.set_size(0);
        whiteout.set_cksum();
        builder
            .append_data(&mut whiteout, ".wh..l2s", std::io::empty())
            .expect("append whiteout");
        let mut store = tar::Header::new_gnu();
        store.set_entry_type(tar::EntryType::Symlink);
        store.set_size(0);
        store.set_cksum();
        builder
            .append_link(&mut store, ".l2s", &outside)
            .expect("append symlink");
        let mut payload = tar::Header::new_gnu();
        payload.set_entry_type(tar::EntryType::Regular);
        payload.set_mode(0o644);
        payload.set_size(7);
        payload.set_cksum();
        builder
            .append_data(&mut payload, "payload", &b"payload"[..])
            .expect("append payload");
        let mut link = tar::Header::new_gnu();
        link.set_entry_type(tar::EntryType::Link);
        link.set_size(0);
        link.set_cksum();
        builder
            .append_link(&mut link, "x", "payload")
            .expect("append hardlink");
        builder.finish().expect("finish tar");
        drop(builder);

        let ignored = apply_layer_blob(&layer, &rootfs).expect("apply layer");

        assert_eq!(
            fs::read_dir(&outside).expect("read outside").count(),
            0,
            "{:?}",
            fs::read_dir(&outside)
                .expect("read outside")
                .map(|e| e.expect("entry").file_name())
                .collect::<Vec<_>>()
        );
        assert!(fs::symlink_metadata(rootfs.join(".l2s"))
            .expect("stat .l2s")
            .is_dir());
        assert_eq!(fs::read(rootfs.join("x")).expect("read x"), b"payload");
        assert_eq!(ignored, 2);
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn a_root_opaque_whiteout_keeps_the_store() {
        let tmp = unique_tmp_dir("oci-l2s-opaque");
        let rootfs = tmp.join("rootfs");
        fs::create_dir_all(rootfs.join(".l2s")).expect("mkdir .l2s");
        fs::write(rootfs.join(".l2s/.l2s.a0001.0002"), b"a").expect("write data");
        fs::write(rootfs.join("old"), b"old").expect("write old");
        let layer = tmp.join("layer.tar");
        write_layer_tar(&layer, &[(".wh..wh..opq", None), ("new", Some(b"new"))]);

        apply_layer_blob(&layer, &rootfs).expect("apply layer");

        assert!(!rootfs.join("old").exists());
        assert_eq!(
            fs::read(rootfs.join(".l2s/.l2s.a0001.0002")).expect("read data"),
            b"a"
        );
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn a_hard_linked_guest_file_is_read_through_its_store() {
        let tmp = unique_tmp_dir("oci-l2s-read");
        let rootfs = tmp.join("rootfs");
        fs::create_dir_all(rootfs.join("etc")).expect("mkdir etc");
        let passwd = "root:x:0:0:root:/root:/bin/sh\n";
        fs::write(rootfs.join("etc/passwd"), passwd).expect("write passwd");

        let linked = link_inside_root(
            &rootfs,
            Path::new("etc/passwd-"),
            Path::new("etc/passwd"),
            true,
        )
        .expect("link");

        assert!(linked);
        assert!(fs::symlink_metadata(rootfs.join("etc/passwd"))
            .expect("stat passwd")
            .file_type()
            .is_symlink());
        for name in ["etc/passwd", "etc/passwd-"] {
            assert_eq!(
                crate::shared::read_rootfs_file(&rootfs, name).expect("read"),
                Some(passwd.to_string()),
                "{}",
                name
            );
        }
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn a_link_into_another_container_stays_a_guest_path() {
        let tmp = unique_tmp_dir("oci-link-other-root");
        let rootfs = tmp.join("box/rootfs");
        fs::create_dir_all(rootfs.join("etc")).expect("mkdir etc");
        for (name, target) in [
            ("other", tmp.join("other/rootfs/etc/data")),
            ("sibling", tmp.join("box/rootfs2/etc/data")),
        ] {
            fs::create_dir_all(target.parent().unwrap()).expect("mkdir target");
            fs::write(&target, b"host").expect("write target");
            symlink(&target, rootfs.join("etc").join(name)).expect("symlink");

            assert_eq!(
                resolve_in_root(&rootfs, &Path::new("etc").join(name), true).expect("resolve"),
                rootfs.join(target.strip_prefix("/").unwrap())
            );
        }
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn resolve_in_root_follows_forty_links_and_refuses_a_loop() {
        let tmp = unique_tmp_dir("oci-resolve-link-limit");
        let rootfs = tmp.join("rootfs");
        fs::create_dir_all(&rootfs).expect("mkdir rootfs");
        fs::write(rootfs.join("l40"), b"end").expect("write end");
        for n in (0..40).rev() {
            symlink(format!("l{}", n + 1), rootfs.join(format!("l{}", n))).expect("symlink");
        }
        symlink("loop-b", rootfs.join("loop-a")).expect("symlink loop-a");
        symlink("loop-a", rootfs.join("loop-b")).expect("symlink loop-b");

        assert_eq!(
            resolve_in_root(&rootfs, Path::new("l0"), true),
            Ok(rootfs.join("l40"))
        );
        assert_eq!(
            resolve_in_root(&rootfs, Path::new("loop-a"), true),
            Err("too many symlinks in loop-a".to_string())
        );
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn resolve_in_root_reports_a_path_through_a_file() {
        let tmp = unique_tmp_dir("oci-resolve-through-file");
        let rootfs = tmp.join("rootfs");
        fs::create_dir_all(&rootfs).expect("mkdir rootfs");
        fs::write(rootfs.join("file"), b"data").expect("write file");

        let err = resolve_in_root(&rootfs, Path::new("file/x"), true).expect_err("not a dir");
        assert!(err.starts_with("stat "), "{}", err);
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn a_url_is_shown_without_its_query_fragment_or_userinfo() {
        for (url, shown) in [
            (
                "https://user:secret@cdn.example/a/rootfs.tar.xz?token=secret#secret",
                "https://cdn.example/a/rootfs.tar.xz",
            ),
            (
                "https://secret@cdn.example/a/rootfs.tar.xz",
                "https://cdn.example/a/rootfs.tar.xz",
            ),
            (
                "https://cdn.example/a/rootfs.tar.xz",
                "https://cdn.example/a/rootfs.tar.xz",
            ),
            ("not a url?token=secret", "not a url"),
            ("not a url#secret", "not a url"),
        ] {
            assert_eq!(redact_url(url), shown, "{}", url);
        }
    }

    #[test]
    fn a_failed_blob_download_never_shows_the_redirect_secret() {
        use crate::test_http::*;
        let secret = format!("{}/blob?token=secret#secret", closed_base());
        let server = serve(vec![redirect(&secret)]);
        let tmp = unique_tmp_dir("oci-blob-redirect-secret");
        let rt = tokio::runtime::Runtime::new().expect("runtime");

        let err = rt
            .block_on(download_blob_with_bearer(
                &format!("{}/v2/test/blobs/sha256:blob", server.base),
                &tmp.join("blob"),
                "sha256:0000000000000000000000000000000000000000000000000000000000000000",
                None,
            ))
            .expect_err("download fails");

        assert!(!err.contains("secret"), "{}", err);
        assert!(err.contains("/blob"), "{}", err);
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn a_failed_token_request_never_shows_the_realm_secret() {
        let client = http_client("pr-cli-oci/0.1", std::time::Duration::from_secs(5)).unwrap();
        let challenge = BearerChallenge {
            realm: format!(
                "{}/token?token=secret",
                crate::test_http::closed_base().replacen("http://", "http://u:secret@", 1)
            ),
            service: Some("secret".to_string()),
            scope: None,
        };
        let rt = tokio::runtime::Runtime::new().expect("runtime");

        let err = rt
            .block_on(fetch_bearer_token(&client, &challenge))
            .expect_err("token request fails");

        assert!(!err.contains("secret"), "{}", err);
        assert!(err.contains("/token"), "{}", err);
    }

    #[test]
    fn a_link_under_either_spelling_of_the_rootfs_maps_inside_it() {
        let rootfs = Path::new("/data/data/id.or.oo.pr/files/c/rootfs");
        for target in [
            "/data/data/id.or.oo.pr/files/c/rootfs/.l2s/x",
            "/data/user/0/id.or.oo.pr/files/c/rootfs/.l2s/x",
        ] {
            assert_eq!(
                path_under_root(rootfs, Path::new(target)),
                Some(PathBuf::from(".l2s/x")),
                "{}",
                target
            );
        }
        for target in [
            "/data/user/0/id.or.oo.pr/files/d/rootfs/x",
            "/data/data/id.or.oo.pr/files/c/rootfs2/x",
            "/etc/passwd",
        ] {
            assert_eq!(
                path_under_root(rootfs, Path::new(target)),
                None,
                "{}",
                target
            );
        }
    }

    #[test]
    fn link_inside_root_copies_when_the_store_is_not_a_directory() {
        let tmp = unique_tmp_dir("oci-l2s-not-dir");
        let rootfs = tmp.join("rootfs");
        let outside = tmp.join("outside");
        fs::create_dir_all(&rootfs).expect("mkdir rootfs");
        fs::create_dir_all(&outside).expect("mkdir outside");
        symlink(&outside, rootfs.join(".l2s")).expect("symlink .l2s");
        fs::write(rootfs.join("payload"), b"payload").expect("write payload");

        let linked =
            link_inside_root(&rootfs, Path::new("x"), Path::new("payload"), true).expect("link");

        assert!(linked);
        assert_eq!(fs::read_dir(&outside).expect("read outside").count(), 0);
        assert!(fs::symlink_metadata(rootfs.join("payload"))
            .expect("stat payload")
            .is_file());
        assert!(fs::symlink_metadata(rootfs.join("x"))
            .expect("stat x")
            .is_file());
        assert_eq!(fs::read(rootfs.join("x")).expect("read x"), b"payload");
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn a_hardlink_to_a_symlink_that_only_looks_like_link2symlink_stays_a_symlink() {
        let tmp = unique_tmp_dir("oci-hardlink-l2s-lookalike");
        let rootfs = tmp.join("rootfs");
        let outside = tmp.join("outside");
        fs::create_dir_all(&outside).expect("mkdir outside");
        fs::write(outside.join(".l2s.key0001.0002"), b"secret").expect("seed data");
        symlink(
            outside.join(".l2s.key0001.0002"),
            outside.join(".l2s.key0001"),
        )
        .expect("seed link");
        fs::create_dir_all(rootfs.join("tmp")).expect("mkdir tmp");
        fs::write(rootfs.join("tmp/.l2s.own0001.0002"), b"own").expect("seed inner data");
        symlink(
            rootfs.join("tmp/.l2s.own0001.0002"),
            rootfs.join("tmp/.l2s.own0001"),
        )
        .expect("seed inner link");
        fs::create_dir_all(rootfs.join(".l2s")).expect("mkdir .l2s");
        fs::write(rootfs.join(".l2s/.l2s.mid0001.0002"), b"mid").expect("seed l2s data");
        symlink(
            rootfs.join(".l2s/.l2s.mid0001.0002"),
            outside.join(".l2s.mid0001"),
        )
        .expect("seed outside intermediate");
        fs::write(outside.join(".l2s.far0001.0002"), b"far").expect("seed outside data");
        symlink(
            outside.join(".l2s.far0001.0002"),
            rootfs.join(".l2s/.l2s.far0001"),
        )
        .expect("seed l2s intermediate");
        let to_outside = outside.join(".l2s.key0001");
        let to_inner = rootfs.join("tmp/.l2s.own0001");
        let to_outside_intermediate = outside.join(".l2s.mid0001");
        let to_outside_data = rootfs.join(".l2s/.l2s.far0001");
        let layer = tmp.join("layer.tar");
        write_layer_tar_with_links(
            &layer,
            None,
            &[
                ("usr/bin/a", to_outside.to_str().unwrap(), false),
                ("usr/bin/a2", "usr/bin/a", true),
                ("usr/bin/b", to_inner.to_str().unwrap(), false),
                ("usr/bin/b2", "usr/bin/b", true),
                (
                    "usr/bin/c",
                    to_outside_intermediate.to_str().unwrap(),
                    false,
                ),
                ("usr/bin/c2", "usr/bin/c", true),
                ("usr/bin/d", to_outside_data.to_str().unwrap(), false),
                ("usr/bin/d2", "usr/bin/d", true),
            ],
        );

        apply_layer_blob(&layer, &rootfs).expect("apply layer");

        assert_eq!(
            fs::read_link(rootfs.join("usr/bin/a2")).expect("a2"),
            to_outside
        );
        assert_eq!(
            fs::read_link(rootfs.join("usr/bin/b2")).expect("b2"),
            to_inner
        );
        assert_eq!(
            fs::read(outside.join(".l2s.key0001.0002")).expect("outside data"),
            b"secret"
        );
        assert_eq!(
            fs::read(rootfs.join("tmp/.l2s.own0001.0002")).expect("inner data"),
            b"own"
        );
        assert_eq!(
            fs::read_link(rootfs.join("usr/bin/c2")).expect("c2"),
            to_outside_intermediate
        );
        assert_eq!(
            fs::read_link(rootfs.join("usr/bin/d2")).expect("d2"),
            to_outside_data
        );
        assert_eq!(
            fs::read(rootfs.join(".l2s/.l2s.mid0001.0002")).expect("l2s data"),
            b"mid"
        );
        assert_eq!(
            fs::read(outside.join(".l2s.far0001.0002")).expect("outside data"),
            b"far"
        );
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn a_later_layer_replacing_a_linked_name_leaves_the_other_names_alone() {
        let tmp = unique_tmp_dir("oci-hardlink-l2s-replaced");
        let rootfs = tmp.join("rootfs");
        let first = tmp.join("first.tar");
        let second = tmp.join("second.tar");
        write_layer_tar_with_links(
            &first,
            Some(("usr/bin/coreutils", b"v1")),
            &[("usr/bin/ls", "usr/bin/coreutils", true)],
        );
        write_layer_tar(&second, &[("usr/bin/coreutils", Some(b"v2"))]);

        apply_layer_blob(&first, &rootfs).expect("apply first layer");
        apply_layer_blob(&second, &rootfs).expect("apply second layer");

        assert_eq!(
            fs::read(rootfs.join("usr/bin/coreutils")).expect("coreutils"),
            b"v2"
        );
        assert_eq!(fs::read(rootfs.join("usr/bin/ls")).expect("ls"), b"v1");
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn move_into_l2s_skips_a_taken_intermediate_number() {
        let tmp = unique_tmp_dir("l2s-taken-intermediate");
        let l2s = tmp.join(".l2s");
        fs::create_dir_all(&l2s).expect("mkdir");
        symlink("nowhere", l2s.join(".l2s.tool0001")).expect("plant");
        let source = tmp.join("tool");
        fs::write(&source, b"mine").expect("source");

        let intermediate = move_into_l2s(&l2s, &source)
            .expect("move")
            .expect("a free number");

        assert_eq!(intermediate, l2s.join(".l2s.tool0002"));
        assert_eq!(fs::read(&source).expect("source"), b"mine");
        assert_eq!(
            fs::read(l2s.join(".l2s.tool0002.0002")).expect("data"),
            b"mine"
        );
        assert!(fs::symlink_metadata(l2s.join(".l2s.tool0001")).is_ok());
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn move_into_l2s_skips_a_number_whose_data_name_exists() {
        let tmp = unique_tmp_dir("l2s-taken-data");
        let l2s = tmp.join(".l2s");
        fs::create_dir_all(&l2s).expect("mkdir");
        fs::write(l2s.join(".l2s.tool0001.0002"), b"other").expect("plant");
        let source = tmp.join("tool");
        fs::write(&source, b"mine").expect("source");

        let intermediate = move_into_l2s(&l2s, &source)
            .expect("move")
            .expect("a free number");

        assert_eq!(intermediate, l2s.join(".l2s.tool0002"));
        assert_eq!(fs::read(&source).expect("source"), b"mine");
        assert_eq!(
            fs::read(l2s.join(".l2s.tool0001.0002")).expect("stale"),
            b"other"
        );
        assert!(fs::symlink_metadata(l2s.join(".l2s.tool0001")).is_err());
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn move_into_l2s_uses_number_1000_when_1_to_999_are_taken() {
        let tmp = unique_tmp_dir("l2s-past-999");
        let l2s = tmp.join(".l2s");
        fs::create_dir_all(&l2s).expect("mkdir");
        for n in 1..=999 {
            symlink("nowhere", l2s.join(format!(".l2s.tool{:04}", n))).expect("plant");
        }
        let source = tmp.join("tool");
        fs::write(&source, b"mine").expect("source");

        let intermediate = move_into_l2s(&l2s, &source)
            .expect("move")
            .expect("a free number");

        assert_eq!(intermediate, l2s.join(".l2s.tool1000"));
        assert_eq!(fs::read(&source).expect("source"), b"mine");
        assert_eq!(
            fs::read(l2s.join(".l2s.tool1000.0002")).expect("data"),
            b"mine"
        );
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn add_l2s_name_never_overwrites_the_next_count() {
        let tmp = unique_tmp_dir("l2s-next-count-taken");
        let l2s = tmp.join(".l2s");
        fs::create_dir_all(&l2s).expect("mkdir");
        let intermediate = l2s.join(".l2s.tool0001");
        let data = l2s.join(".l2s.tool0001.0002");
        let taken = l2s.join(".l2s.tool0001.0003");
        fs::write(&data, b"mine").expect("data");
        symlink(&data, &intermediate).expect("intermediate");
        fs::write(&taken, b"other").expect("plant");

        assert!(add_l2s_name(&intermediate).is_err());

        assert_eq!(fs::read(&taken).expect("taken"), b"other");
        assert_eq!(fs::read_link(&intermediate).expect("intermediate"), data);
        assert_eq!(fs::read(&intermediate).expect("data"), b"mine");
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn add_l2s_name_repoints_the_intermediate_and_leaves_no_temporary() {
        let tmp = unique_tmp_dir("l2s-repoint");
        let l2s = tmp.join(".l2s");
        fs::create_dir_all(&l2s).expect("mkdir");
        let intermediate = l2s.join(".l2s.tool0001");
        let data = l2s.join(".l2s.tool0001.0002");
        fs::write(&data, b"mine").expect("data");
        symlink(&data, &intermediate).expect("intermediate");

        assert_eq!(add_l2s_name(&intermediate).expect("add"), intermediate);

        assert_eq!(
            fs::read_link(&intermediate).expect("intermediate"),
            l2s.join(".l2s.tool0001.0003")
        );
        assert_eq!(fs::read(&intermediate).expect("data"), b"mine");
        assert!(fs::symlink_metadata(l2s.join(".l2s.tool0001.new")).is_err());
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn move_into_l2s_is_none_when_every_number_is_taken() {
        let tmp = unique_tmp_dir("l2s-full");
        let l2s = tmp.join(".l2s");
        fs::create_dir_all(&l2s).expect("mkdir");
        for n in 1..=9999 {
            symlink("nowhere", l2s.join(format!(".l2s.tool{:04}", n))).expect("plant");
        }
        let source = tmp.join("tool");
        fs::write(&source, b"mine").expect("source");

        assert_eq!(move_into_l2s(&l2s, &source).expect("move"), None);

        assert_eq!(fs::read(&source).expect("source"), b"mine");
        assert!(!fs::symlink_metadata(&source)
            .expect("lstat")
            .file_type()
            .is_symlink());
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn hardlink_below_an_absolute_symlink_lands_inside_the_rootfs() {
        let tmp = unique_tmp_dir("oci-hardlink-absolute-symlink");
        let rootfs = tmp.join("rootfs");
        fs::create_dir_all(rootfs.join("run")).expect("mkdir run");
        fs::create_dir_all(rootfs.join("var")).expect("mkdir var");
        symlink("/run", rootfs.join("var/run")).expect("symlink var/run");

        let layer = tmp.join("layer.tar");
        write_layer_tar_with_hardlink(&layer, "var/run/perl", "usr/bin/perl", true);

        apply_layer_blob(&layer, &rootfs).expect("apply layer");
        assert_eq!(fs::read(rootfs.join("run/perl")).expect("read"), b"payload");
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn hardlink_is_not_created_through_a_symlinked_parent() {
        let tmp = unique_tmp_dir("oci-hardlink-symlink-destination");
        let outside = tmp.join("outside");
        fs::create_dir_all(&outside).expect("mkdir outside");
        fs::write(outside.join("victim"), b"victim").expect("seed victim");
        let rootfs = tmp.join("rootfs");
        fs::create_dir_all(&rootfs).expect("mkdir rootfs");
        symlink(&outside, rootfs.join("etc")).expect("symlink etc");

        let layer = tmp.join("layer.tar");
        write_layer_tar_with_hardlink(&layer, "etc/victim", "usr/bin/perl", true);

        apply_layer_blob(&layer, &rootfs).expect("apply layer");
        let rerooted = rootfs
            .join(outside.strip_prefix("/").unwrap())
            .join("victim");
        assert_eq!(fs::read(rerooted).expect("read re-rooted link"), b"payload");
        assert_eq!(
            fs::read(outside.join("victim")).expect("read victim"),
            b"victim"
        );
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn hardlink_source_is_not_taken_through_a_symlinked_parent() {
        let tmp = unique_tmp_dir("oci-hardlink-symlink-source");
        let outside = tmp.join("outside");
        fs::create_dir_all(&outside).expect("mkdir outside");
        fs::write(outside.join("key"), b"secret").expect("seed key");
        let rootfs = tmp.join("rootfs");
        fs::create_dir_all(&rootfs).expect("mkdir rootfs");
        symlink(&outside, rootfs.join("secret")).expect("symlink secret");

        let layer = tmp.join("layer.tar");
        write_layer_tar_with_hardlink(&layer, "stolen", "secret/key", false);

        assert!(apply_layer_blob(&layer, &rootfs).is_err());
        assert!(fs::symlink_metadata(rootfs.join("stolen")).is_err());
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn hardlink_through_a_symlink_that_stays_inside_the_rootfs_still_works() {
        let tmp = unique_tmp_dir("oci-hardlink-inner-symlink");
        let rootfs = tmp.join("rootfs");
        fs::create_dir_all(rootfs.join("usr/bin")).expect("mkdir usr/bin");
        symlink("usr/bin", rootfs.join("bin")).expect("symlink bin");

        let layer = tmp.join("layer.tar");
        write_layer_tar_with_hardlink(&layer, "bin/perl5", "usr/bin/perl", true);

        apply_layer_blob(&layer, &rootfs).expect("apply layer");
        assert_eq!(
            fs::read(rootfs.join("usr/bin/perl5")).expect("read link"),
            b"payload"
        );
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn late_regular_whiteout_does_not_remove_same_layer_files() {
        let tmp = unique_tmp_dir("oci-whiteout-late");
        let rootfs = tmp.join("rootfs");
        fs::create_dir_all(rootfs.join("etc")).expect("mkdir rootfs");
        fs::write(rootfs.join("etc/base.conf"), b"base").expect("seed base");

        let layer = tmp.join("layer.tar");
        write_layer_tar(
            &layer,
            &[("etc/new.conf", Some(b"new")), ("etc/.wh.new.conf", None)],
        );
        apply_layer_blob(&layer, &rootfs).expect("apply layer");

        assert_eq!(
            fs::read(rootfs.join("etc/new.conf")).expect("read new file"),
            b"new"
        );
        assert_eq!(
            fs::read(rootfs.join("etc/base.conf")).expect("read base file"),
            b"base"
        );
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn applies_opaque_whiteout_for_directory() {
        let tmp = unique_tmp_dir("oci-whiteout-opq");
        let rootfs = tmp.join("rootfs");
        fs::create_dir_all(rootfs.join("var/cache")).expect("mkdir cache");
        fs::write(rootfs.join("var/cache/a"), b"a").expect("seed a");
        fs::write(rootfs.join("var/cache/b"), b"b").expect("seed b");

        let layer = tmp.join("layer.tar.gz");
        write_gzip_layer_tar(
            &layer,
            &[
                ("var/cache/.wh..wh..opq", None),
                ("var/cache/new", Some(b"new")),
            ],
        );
        apply_layer_blob(&layer, &rootfs).expect("apply gzip layer");

        assert!(!rootfs.join("var/cache/a").exists());
        assert!(!rootfs.join("var/cache/b").exists());
        assert_eq!(
            fs::read(rootfs.join("var/cache/new")).expect("read new"),
            b"new"
        );
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn opaque_whiteout_removes_stale_children_in_mixed_subdir() {
        let tmp = unique_tmp_dir("oci-whiteout-mixed-subdir");
        let rootfs = tmp.join("rootfs");
        fs::create_dir_all(rootfs.join("var/cache/sub")).expect("mkdir subdir");
        fs::write(rootfs.join("var/cache/sub/old"), b"old").expect("seed old");

        let layer = tmp.join("layer.tar");
        write_layer_tar(
            &layer,
            &[
                ("var/cache/sub/new", Some(b"new")),
                ("var/cache/.wh..wh..opq", None),
            ],
        );
        apply_layer_blob(&layer, &rootfs).expect("apply layer");

        assert!(!rootfs.join("var/cache/sub/old").exists());
        assert_eq!(
            fs::read(rootfs.join("var/cache/sub/new")).expect("read new"),
            b"new"
        );
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn opaque_whiteout_does_not_follow_symlink_parent() {
        let tmp = unique_tmp_dir("oci-whiteout-symlink-parent");
        let outside = tmp.join("outside");
        fs::create_dir_all(&outside).expect("mkdir outside");
        fs::write(outside.join("victim"), b"victim").expect("seed victim");

        let rootfs = tmp.join("rootfs");
        fs::create_dir_all(&rootfs).expect("mkdir rootfs");
        symlink(&outside, rootfs.join("etc")).expect("symlink etc");

        let layer = tmp.join("layer.tar");
        write_layer_tar(&layer, &[("etc/.wh..wh..opq", None)]);
        apply_layer_blob(&layer, &rootfs).expect("apply layer");

        assert_eq!(
            fs::read(outside.join("victim")).expect("read victim"),
            b"victim"
        );
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn regular_whiteout_does_not_follow_symlink_parent() {
        let tmp = unique_tmp_dir("oci-whiteout-symlink-regular");
        let outside = tmp.join("outside");
        fs::create_dir_all(&outside).expect("mkdir outside");
        fs::write(outside.join("victim"), b"victim").expect("seed victim");

        let rootfs = tmp.join("rootfs");
        fs::create_dir_all(&rootfs).expect("mkdir rootfs");
        symlink(&outside, rootfs.join("etc")).expect("symlink etc");

        let layer = tmp.join("layer.tar");
        write_layer_tar(&layer, &[("etc/.wh.victim", None)]);
        apply_layer_blob(&layer, &rootfs).expect("apply layer");

        assert_eq!(
            fs::read(outside.join("victim")).expect("read victim"),
            b"victim"
        );
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn regular_whiteout_does_not_follow_nested_symlink_ancestor() {
        let tmp = unique_tmp_dir("oci-whiteout-symlink-nested-regular");
        let outside = tmp.join("outside");
        fs::create_dir_all(outside.join("b")).expect("mkdir outside/b");
        fs::write(outside.join("b/victim"), b"victim").expect("seed victim");

        let rootfs = tmp.join("rootfs");
        fs::create_dir_all(&rootfs).expect("mkdir rootfs");
        symlink(&outside, rootfs.join("a")).expect("symlink a");

        let layer = tmp.join("layer.tar");
        write_layer_tar(&layer, &[("a/b/.wh.victim", None)]);
        apply_layer_blob(&layer, &rootfs).expect("apply layer");

        assert_eq!(
            fs::read(outside.join("b/victim")).expect("read victim"),
            b"victim"
        );
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn opaque_whiteout_does_not_follow_nested_symlink_ancestor() {
        let tmp = unique_tmp_dir("oci-whiteout-symlink-nested-opaque");
        let outside = tmp.join("outside");
        fs::create_dir_all(outside.join("b")).expect("mkdir outside/b");
        fs::write(outside.join("b/victim"), b"victim").expect("seed victim");

        let rootfs = tmp.join("rootfs");
        fs::create_dir_all(&rootfs).expect("mkdir rootfs");
        symlink(&outside, rootfs.join("a")).expect("symlink a");

        let layer = tmp.join("layer.tar");
        write_layer_tar(&layer, &[("a/b/.wh..wh..opq", None)]);
        apply_layer_blob(&layer, &rootfs).expect("apply layer");

        assert_eq!(
            fs::read(outside.join("b/victim")).expect("read victim"),
            b"victim"
        );
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn builds_blob_url_and_cache_path() {
        let cache = Path::new("/tmp/blobs");
        let path = blob_path(cache, "sha256:abc123").expect("blob path");
        assert_eq!(path, Path::new("/tmp/blobs/sha256_abc123"));
        assert_eq!(
            blob_url(
                "https://registry-1.docker.io/",
                "library/debian",
                "sha256:deadbeef"
            ),
            "https://registry-1.docker.io/v2/library/debian/blobs/sha256:deadbeef"
        );
    }

    #[test]
    fn accepts_valid_sha256_digest() {
        let normalized = normalize_expected_sha256(
            "sha256:ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789",
        )
        .expect("normalize digest");
        assert_eq!(
            normalized,
            "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789"
        );
    }

    #[test]
    fn rejects_invalid_digest_algorithm_or_length() {
        assert!(normalize_expected_sha256("sha512:abcd").is_err());
        assert!(normalize_expected_sha256("sha256:abcd").is_err());
        assert!(normalize_expected_sha256("not-a-digest").is_err());
    }

    fn sha256_digest(bytes: &[u8]) -> String {
        format!("sha256:{}", hex_lower(&sha2::Sha256::digest(bytes)))
    }

    fn serve_blob(
        content_length: usize,
        head: Vec<u8>,
        tail: Option<(std::sync::mpsc::Receiver<()>, Vec<u8>)>,
    ) -> (String, std::thread::JoinHandle<()>) {
        use std::io::{BufRead, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let url = format!(
            "http://{}/v2/test/blobs/sha256:blob",
            listener.local_addr().expect("local addr")
        );
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut reader = std::io::BufReader::new(stream.try_clone().expect("clone stream"));
            let mut line = String::new();
            loop {
                line.clear();
                reader.read_line(&mut line).expect("read request");
                if line == "\r\n" || line.is_empty() {
                    break;
                }
            }
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                content_length
            )
            .expect("write response head");
            stream.write_all(&head).expect("write body head");
            stream.flush().expect("flush body head");
            if let Some((gate, rest)) = tail {
                gate.recv().expect("wait for release");
                stream.write_all(&rest).expect("write body tail");
            }
        });
        (url, server)
    }

    fn test_body() -> Vec<u8> {
        (0..64 * 1024).map(|i| (i % 251) as u8).collect()
    }

    fn quick(attempts: u32) -> Retry {
        Retry {
            attempts,
            first_delay: std::time::Duration::from_millis(10),
            stall: std::time::Duration::from_millis(300),
        }
    }

    fn fetch_layer(
        base: &str,
        body: &[u8],
        token: &mut Option<String>,
        retry: Retry,
    ) -> (Result<(), String>, Vec<u8>) {
        let tmp = unique_tmp_dir("oci-layer-retry");
        let blob = tmp.join("blob");
        let url = format!("{}/v2/test/blobs/x", base);
        let result = tokio::runtime::Runtime::new()
            .expect("runtime")
            .block_on(download_layer(
                &url,
                &blob,
                &sha256_digest(body),
                token,
                retry,
            ));
        let bytes = fs::read(&blob).unwrap_or_default();
        let _ = fs::remove_dir_all(&tmp);
        (result, bytes)
    }

    #[test]
    fn a_quoted_scope_with_a_comma_is_parsed() {
        let challenge = parse_bearer_challenge(
            r#"Bearer realm="https://auth.example/token",service="reg",scope="repository:a/b:pull,push""#,
        )
        .expect("challenge");

        assert_eq!(challenge.realm, "https://auth.example/token");
        assert_eq!(challenge.service.as_deref(), Some("reg"));
        assert_eq!(challenge.scope.as_deref(), Some("repository:a/b:pull,push"));
    }

    #[test]
    fn an_escaped_quote_inside_a_parameter_is_kept() {
        let challenge = parse_bearer_challenge(r#"Bearer realm="https://a/t", service="r\"eg""#)
            .expect("challenge");

        assert_eq!(challenge.service.as_deref(), Some(r#"r"eg"#));
    }

    #[test]
    fn the_bearer_scheme_is_case_insensitive() {
        for header in [
            r#"bearer realm="https://a/t""#,
            r#"BEARER   realm="https://a/t""#,
        ] {
            let challenge = parse_bearer_challenge(header).expect(header);
            assert_eq!(challenge.realm, "https://a/t");
        }
    }

    #[test]
    fn a_challenge_for_another_scheme_is_refused() {
        assert!(parse_bearer_challenge(r#"Basic realm="https://a/t""#).is_none());
        assert!(parse_bearer_challenge(r#"Bearerx realm="https://a/t""#).is_none());
    }

    #[test]
    fn unquoted_parameters_and_unknown_keys_are_accepted() {
        let challenge = parse_bearer_challenge(
            r#"Bearer error=invalid_token, realm="https://a/t", service=reg"#,
        )
        .expect("challenge");

        assert_eq!(challenge.realm, "https://a/t");
        assert_eq!(challenge.service.as_deref(), Some("reg"));
        assert_eq!(challenge.scope, None);
    }

    #[test]
    fn a_layer_download_retries_a_server_error() {
        use crate::test_http::*;
        let body = test_body();
        let server = serve(vec![status("503 Service Unavailable"), ok(&body)]);

        let (result, bytes) = fetch_layer(&server.base, &body, &mut None, quick(3));

        result.expect("second attempt succeeds");
        assert_eq!(bytes, body);
        assert_eq!(server.requests().len(), 2);
    }

    #[test]
    fn a_missing_layer_is_not_retried() {
        use crate::test_http::*;
        let body = test_body();
        let server = serve(vec![status("404 Not Found"), ok(&body)]);

        let (result, _) = fetch_layer(&server.base, &body, &mut None, quick(3));

        assert!(result.is_err());
        assert_eq!(server.requests().len(), 1);
    }

    #[test]
    fn a_layer_download_gives_up_after_its_attempts() {
        use crate::test_http::*;
        let body = test_body();
        let server = serve(vec![
            status("500 Internal Server Error"),
            status("500 Internal Server Error"),
            status("500 Internal Server Error"),
            ok(&body),
        ]);

        let (result, _) = fetch_layer(&server.base, &body, &mut None, quick(3));

        assert!(result.is_err());
        assert_eq!(server.requests().len(), 3);
    }

    #[test]
    fn a_stalled_layer_download_is_retried() {
        use crate::test_http::*;
        let body = test_body();
        let server = serve(vec![
            Step::Stall {
                body: body.clone(),
                sent: body.len() / 2,
                pause: std::time::Duration::from_secs(3),
            },
            ok(&body),
        ]);
        let started = std::time::Instant::now();

        let (result, bytes) = fetch_layer(&server.base, &body, &mut None, quick(3));

        result.expect("retry after the stall succeeds");
        assert_eq!(bytes, body);
        assert!(
            started.elapsed() < std::time::Duration::from_secs(2),
            "{:?}",
            started.elapsed()
        );
    }

    #[test]
    fn a_layer_download_refreshes_an_expired_token() {
        use crate::test_http::*;
        let body = test_body();
        let auth = serve(vec![ok(br#"{"token":"fresh"}"#)]);
        let challenge = format!(
            "Bearer realm=\"{}/token\",service=\"registry\",scope=\"repository:test:pull\"",
            auth.base
        );
        let registry = serve(vec![
            Step::Reply {
                status: "401 Unauthorized",
                headers: vec![("WWW-Authenticate".to_string(), challenge)],
                body: Vec::new(),
            },
            ok(&body),
        ]);
        let mut token = Some("stale".to_string());

        let (result, bytes) = fetch_layer(&registry.base, &body, &mut token, quick(3));

        result.expect("download with a fresh token");
        assert_eq!(bytes, body);
        assert_eq!(token.as_deref(), Some("fresh"));
        let auths: Vec<Option<String>> = registry
            .requests()
            .into_iter()
            .map(|r| r.authorization)
            .collect();
        assert_eq!(
            auths,
            vec![
                Some("Bearer stale".to_string()),
                Some("Bearer fresh".to_string())
            ]
        );
    }

    #[test]
    fn a_failed_layer_download_never_shows_the_url_secret() {
        use crate::test_http::*;
        let body = test_body();
        let rt = tokio::runtime::Runtime::new().expect("runtime");
        let tmp = unique_tmp_dir("oci-layer-secret");
        let cases = vec![
            (ok(&body), sha256_digest(b"other")),
            (
                Step::Truncated {
                    body: body.clone(),
                    sent: body.len() / 2,
                },
                sha256_digest(&body),
            ),
        ];
        for (step, digest) in cases {
            let server = serve(vec![step]);
            let url = format!("{}/blob?token=secret", server.base);
            let err = rt
                .block_on(download_layer(
                    &url,
                    &tmp.join("b"),
                    &digest,
                    &mut None,
                    quick(1),
                ))
                .expect_err("fails");
            assert!(!err.contains("secret"), "{}", err);
            assert!(err.contains("/blob"), "{}", err);
        }
        let url = format!("{}/blob?token=secret", closed_base());
        let err = rt
            .block_on(download_layer(
                &url,
                &tmp.join("b"),
                &sha256_digest(&body),
                &mut None,
                quick(1),
            ))
            .expect_err("refused");
        assert!(!err.contains("secret"), "{}", err);
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn whitespace_around_equals_in_a_challenge_is_allowed() {
        let challenge = parse_bearer_challenge(r#"Bearer realm = "https://a/t" , service =reg"#)
            .expect("challenge");

        assert_eq!(challenge.realm, "https://a/t");
        assert_eq!(challenge.service.as_deref(), Some("reg"));
    }

    #[test]
    fn a_layer_download_refreshes_its_token_only_once() {
        use crate::test_http::*;
        let body = test_body();
        let auth = serve(vec![
            ok(br#"{"token":"fresh"}"#),
            ok(br#"{"token":"again"}"#),
        ]);
        let challenge = format!("Bearer realm=\"{}/token\"", auth.base);
        let denied = || Step::Reply {
            status: "401 Unauthorized",
            headers: vec![("WWW-Authenticate".to_string(), challenge.clone())],
            body: Vec::new(),
        };
        let registry = serve(vec![denied(), denied(), ok(&body)]);

        let (result, _) = fetch_layer(&registry.base, &body, &mut None, quick(3));

        let err = result.expect_err("a second 401 is final");
        assert!(err.contains("HTTP 401"), "{}", err);
        assert_eq!(registry.requests().len(), 2);
        assert_eq!(auth.requests().len(), 1);
    }

    #[test]
    fn blob_matches_digest_rejects_truncated_content() {
        let tmp = unique_tmp_dir("oci-blob-digest");
        let body = test_body();
        let digest = sha256_digest(&body);
        let blob = tmp.join("sha256_blob");
        fs::write(&blob, &body).expect("write blob");
        assert!(blob_matches_digest(&blob, &digest).expect("hash blob"));
        fs::write(&blob, &body[..body.len() / 2]).expect("truncate blob");
        assert!(!blob_matches_digest(&blob, &digest).expect("hash truncated blob"));
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn download_keeps_the_final_name_absent_until_the_blob_is_complete() {
        let tmp = unique_tmp_dir("oci-download-in-progress");
        let body = test_body();
        let digest = sha256_digest(&body);
        let (head, rest) = body.split_at(body.len() / 2);
        let (release, gate) = std::sync::mpsc::channel();
        let (url, server) = serve_blob(body.len(), head.to_vec(), Some((gate, rest.to_vec())));
        let destination = tmp.join("sha256_blob");
        let partial = partial_blob_path(&destination);

        let rt = tokio::runtime::Runtime::new().expect("runtime");
        let task = {
            let destination = destination.clone();
            let digest = digest.clone();
            rt.spawn(async move { download_blob(&url, &destination, &digest).await })
        };
        let received = |path: &Path| fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while received(&partial) < head.len() as u64
            && received(&destination) < head.len() as u64
            && std::time::Instant::now() < deadline
        {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let final_name_seen_mid_download = destination.exists();
        let partial_seen_mid_download = received(&partial) == head.len() as u64;
        release.send(()).expect("release server");
        let result = rt.block_on(task).expect("join download");
        server.join().expect("server thread");

        assert!(!final_name_seen_mid_download);
        assert!(partial_seen_mid_download);
        result.expect("download");
        assert_eq!(fs::read(&destination).expect("read blob"), body);
        assert!(!partial.exists());
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn download_leaves_nothing_behind_when_the_connection_drops() {
        let tmp = unique_tmp_dir("oci-download-dropped");
        let body = test_body();
        let digest = sha256_digest(&body);
        let (url, server) = serve_blob(body.len(), body[..body.len() / 2].to_vec(), None);
        let destination = tmp.join("sha256_blob");

        let rt = tokio::runtime::Runtime::new().expect("runtime");
        let result = rt.block_on(download_blob(&url, &destination, &digest));
        server.join().expect("server thread");

        assert!(result.is_err());
        assert!(!destination.exists());
        assert!(!partial_blob_path(&destination).exists());
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn download_leaves_nothing_behind_on_a_digest_mismatch() {
        let tmp = unique_tmp_dir("oci-download-mismatch");
        let body = test_body();
        let digest = sha256_digest(b"another blob");
        let (url, server) = serve_blob(body.len(), body.clone(), None);
        let destination = tmp.join("sha256_blob");

        let rt = tokio::runtime::Runtime::new().expect("runtime");
        let err = rt
            .block_on(download_blob(&url, &destination, &digest))
            .expect_err("digest mismatch");
        server.join().expect("server thread");

        assert!(err.contains("digest mismatch"));
        assert!(!destination.exists());
        assert!(!partial_blob_path(&destination).exists());
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn download_overwrites_a_partial_file_left_by_a_killed_run() {
        let tmp = unique_tmp_dir("oci-download-stale-partial");
        let body = test_body();
        let digest = sha256_digest(&body);
        let destination = tmp.join("sha256_blob");
        let partial = partial_blob_path(&destination);
        fs::write(&partial, vec![0xa5u8; body.len() * 2]).expect("seed stale partial");
        let (url, server) = serve_blob(body.len(), body.clone(), None);

        let rt = tokio::runtime::Runtime::new().expect("runtime");
        rt.block_on(download_blob(&url, &destination, &digest))
            .expect("download");
        server.join().expect("server thread");

        assert_eq!(fs::read(&destination).expect("read blob"), body);
        assert!(!partial.exists());
        let _ = fs::remove_dir_all(&tmp);
    }
}
