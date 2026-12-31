//! What each model consists of on disk, and the checksums of what is downloaded.

use super::model::EngineType;
use anyhow::{Context, Result};
use flate2::read::GzDecoder;
use std::fs;
use std::path::{Path, PathBuf};

/// Pinned Hugging Face revisions. A fixed commit means the files (and their
/// checksums below) cannot change under an already released voicr.
pub const WHISPER_CPP_URL: &str =
    "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1";
pub const MOONSHINE_URL: &str =
    "https://huggingface.co/moonshine-ai/moonshine/resolve/48b4e427b587bcf67797a5be706d6ddc4a298149/onnx/merged";
pub const INDIC_CONFORMER_URL: &str =
    "https://huggingface.co/sulabhkatiyar/indicconformer-120m-onnx/resolve/01100e23cb01687e8f47e2b1534044ad77fa98f5";
pub const LID_URL: &str =
    "https://huggingface.co/doanhlt/cabin-lid-ecapa-voxlingua107-onnx/resolve/44f3fb4facf01d97d1c3342807eaf15150b271d2";
pub const VAD_URL: &str = "https://blob.handy.computer/silero_vad_v4.onnx";

/// The tokenizer of each Moonshine Tiny model lives in its own repository.
const MOONSHINE_TOKENIZER_REVISIONS: &[(&str, &str)] = &[
    ("moonshine-tiny", "390624ed33d594443aa4aa221f5b9f283b545b5a"),
    (
        "moonshine-tiny-ar",
        "99e7fee255a87426af8e434b147707495909fbc3",
    ),
    (
        "moonshine-tiny-ja",
        "02ca41b3d9e73db07df9a13f316f2b7497a368e2",
    ),
    (
        "moonshine-tiny-ko",
        "80995f09a256c86c52dea435ba787dc6dfc0ee61",
    ),
    (
        "moonshine-tiny-uk",
        "8cf70f4183733a18b1c2b04543faedaa7ea62103",
    ),
    (
        "moonshine-tiny-vi",
        "d4d20dada16b64c94ca9e1c765fc4d3d968d496e",
    ),
    (
        "moonshine-tiny-zh",
        "3306270959bfe7dd4c1c02a7bd6885933e5d1a9d",
    ),
];

/// SHA-256 of every downloadable file, keyed by the end of its URL.
#[rustfmt::skip]
const CHECKSUMS: &[(&str, &str)] = &[
    ("/ggml-tiny.bin", "be07e048e1e599ad46341c8d2a135645097a538221678b7acdd1b1919c6e1b21"),
    ("/ggml-base.bin", "60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe"),
    ("/ggml-small.bin", "1be3a9b2063867b937e64e2ec7483364a79917e157fa98c5d94b5c1fffea987b"),
    ("/whisper-medium-q4_1.bin", "79283fc1f9fe12ca3248543fbd54b73292164d8df5a16e095e2bceeaaabddf57"),
    ("/ggml-large-v3-turbo.bin", "1fc70f774d38eb169993ac391eea357ef47c88757ef72ee5943879b7e8e2bc69"),
    ("/ggml-large-v3-q5_0.bin", "d75795ecff3f83b5faa89d1900604ad8c780abd5739fae406de19f23ecd98ad1"),
    ("/breeze-asr-q5_k.bin", "8efbf0ce8a3f50fe332b7617da787fb81354b358c288b008d3bdef8359df64c6"),
    ("/parakeet-v2-int8.tar.gz", "ac9b9429984dd565b25097337a887bb7f0f8ac393573661c651f0e7d31563991"),
    ("/parakeet-v3-int8.tar.gz", "43d37191602727524a7d8c6da0eef11c4ba24320f5b4730f1a2497befc2efa77"),
    ("/moonshine-base.tar.gz", "04bf6ab012cfceebd4ac7cf88c1b31d027bbdd3cd704649b692e2e935236b7e8"),
    ("/moonshine-tiny-streaming-en.tar.gz", "465addcfca9e86117415677dfdc98b21edc53537210333a3ecdb58509a80abaf"),
    ("/moonshine-small-streaming-en.tar.gz", "dbb3e1c1832bd88a4ac712f7449a136cc2c9a18c5fe33a12ed1b7cb1cfe9cdd5"),
    ("/moonshine-medium-streaming-en.tar.gz", "07a66f3bff1c77e75a2f637e5a263928a08baae3c29c4c053fc968a9a9373d13"),
    ("/sense-voice-int8.tar.gz", "171d611fe5d353a50bbb741b6f3ef42559b1565685684e9aa888ef563ba3e8a4"),
    ("/giga-am-v3.int8.onnx", "2e3fcb7a7b66030336fd10c2fcfb033bd1dc7e1bf238fe5cfd83b1d0cfc9d28e"),
    ("/silero_vad_v4.onnx", "a35ebf52fd3ce5f1469b2a36158dba761bc47b973ea3382b3186ca15b1f5af28"),
    // Moonshine Tiny
    ("/tiny/float/encoder_model.onnx", "cbbf580f703b2af2137e0f6d14cd87f31cc67bd858bfd8715403a9489982d1a5"),
    ("/tiny/float/decoder_model_merged.onnx", "4131cef00b62942e9cdef691101f2cc7dbbcd828d71eee8c6c46c28fd051d6cb"),
    ("/tiny-ar/float/encoder_model.onnx", "a4f00f174e94614ad882cc129b3cd7d7da75749a497dcfae49f3c492a4ef206a"),
    ("/tiny-ar/float/decoder_model_merged.onnx", "1c3f937331ed45c9d9ead1d7dcf1ffad974bf6338e82a4649e887ad83478e548"),
    ("/tiny-ja/float/encoder_model.onnx", "706fce027c30b6635f9ea6e8bf7284ffbe750bc0e25b5536bf09cc88c9165e14"),
    ("/tiny-ja/float/decoder_model_merged.onnx", "d272171fd7b2353fd55579206527c51e30fc05ea5dea7f4f967eb4dde977b6d0"),
    ("/tiny-ko/float/encoder_model.onnx", "55db07d8cac4a7f482715025fa1a135da432678e9190af02ae6adfd02a1a4fb6"),
    ("/tiny-ko/float/decoder_model_merged.onnx", "cc1455e7a87bed5a7b785eb7582446e36dc4a7aee19695e21002147c6b7cc226"),
    ("/tiny-uk/float/encoder_model.onnx", "da4800da01cd9eea0b1b437fd5fee9c4c8647abdabb1acc455bead7f75e87d66"),
    ("/tiny-uk/float/decoder_model_merged.onnx", "887df456e3ce3f424a1eda32627cc5ce6000efd530b8ac9888cd023e141a41b6"),
    ("/tiny-vi/float/encoder_model.onnx", "902dfab6ed09693198477bcd651b330940b0ee66d5d7f00d785db9c2546ecd66"),
    ("/tiny-vi/float/decoder_model_merged.onnx", "7835bc43ee9d9bb0d95f90c354c9d0fe1ad94ed62f13f9b1452c4a05a33d01ba"),
    ("/tiny-zh/float/encoder_model.onnx", "59232640f7ff735793dfa8bd2b8078f7c1a1bfd63d56c92b93a5a3bcfd1c1c86"),
    ("/tiny-zh/float/decoder_model_merged.onnx", "453ff921ce2749ca9333869bcfd69378a3abbd678801b6277a3510373d96f824"),
    ("390624ed33d594443aa4aa221f5b9f283b545b5a/tokenizer.json", "6579793438bc4fbafffacf699169ff53e3769c5a0a0f5e71cdee8853e8130deb"),
    ("80995f09a256c86c52dea435ba787dc6dfc0ee61/tokenizer.json", "6579793438bc4fbafffacf699169ff53e3769c5a0a0f5e71cdee8853e8130deb"),
    ("99e7fee255a87426af8e434b147707495909fbc3/tokenizer.json", "ad3a2ceb0e84e4da57451d86fa337f8116dcff5f5d106434f8aa0b0de89718b9"),
    ("02ca41b3d9e73db07df9a13f316f2b7497a368e2/tokenizer.json", "ad3a2ceb0e84e4da57451d86fa337f8116dcff5f5d106434f8aa0b0de89718b9"),
    ("8cf70f4183733a18b1c2b04543faedaa7ea62103/tokenizer.json", "ad3a2ceb0e84e4da57451d86fa337f8116dcff5f5d106434f8aa0b0de89718b9"),
    ("d4d20dada16b64c94ca9e1c765fc4d3d968d496e/tokenizer.json", "ad3a2ceb0e84e4da57451d86fa337f8116dcff5f5d106434f8aa0b0de89718b9"),
    ("3306270959bfe7dd4c1c02a7bd6885933e5d1a9d/tokenizer.json", "ad3a2ceb0e84e4da57451d86fa337f8116dcff5f5d106434f8aa0b0de89718b9"),
    // IndicConformer: one vocabulary shared by every language
    ("/vocab.json", "69fb197067f139f7961e70fed986274f366c7d1c26f777aada635f6237b75d43"),
    ("/as/model.onnx", "ab5e85346058f1dbaa631ad52cded7ac779c64522f5c8fbe4216718c348180a5"),
    ("/bn/model.onnx", "2f19f179844ac6cfb0d7e940696fc1dc6535fc725d2aacd4d43c6d1f3e9016f8"),
    ("/gu/model.onnx", "26d581cb44632cbbf11692cad6929972cbc03fc738167716521b61efc571f793"),
    ("/hi/model.onnx", "fb362cae38fd183546d92a614bab2dcb6098702d53efb8e2f6fe850cda43e0d1"),
    ("/kn/model.onnx", "5c5969dbf587e6c6d8ad848a8d3b52e9a48ff57a93889e18bbe6f0d82758b491"),
    ("/ml/model.onnx", "7d58e7c453ad1c2413701d3425e7a37099abd7b20f92a68bc91dba634bb46a14"),
    ("/mr/model.onnx", "f39ebf19d0499aa0a124d4861a05e5c5b0c13a2271114f12302ac56ea161c5ac"),
    ("/or/model.onnx", "8a2075e8a73e17f0a6d5b43f417e77ec46168ff0bf650f7aa0ce20e2710a4e79"),
    ("/pa/model.onnx", "b5b9cb8e50be2b62def54729d4e477dfd151e8f805250b702325916f96006f52"),
    ("/ta/model.onnx", "5770cfa60b7c528cb51c1c863e07ee2e3f47d66005ffb587399caea3f6338cad"),
    ("/te/model.onnx", "5111ab6228bc42abbf62d92c37574bbf5f3c3a39f15426131792e4f61f7171e5"),
    ("/ur/model.onnx", "4b110ae0a306412f20b60ad9a318dd58ba8cf7ca9aec7a01f75deaa00d8f55b9"),
    // Language detector
    ("/ecapa.int8pc.onnx", "adcbcbfdd50e9116adb2885ccef4d328706ef9e3fecc3dd76fbb9471941240c0"),
    ("/labels.txt", "0e81818d853af7cb2c71f4079a42e9ea938f04256a4dded713cd9a427fc99775"),
];

/// Expected SHA-256 of a download, or `None` for a URL voicr does not know.
pub fn checksum(url: &str) -> Option<&'static str> {
    CHECKSUMS
        .iter()
        .find(|(suffix, _)| url.ends_with(suffix))
        .map(|(_, sha256)| *sha256)
}

/// One file to download: the name to store it under, and where it comes from.
#[derive(Debug, Clone, PartialEq)]
pub struct RemoteFile {
    pub name: String,
    pub url: String,
}

/// Expand a catalog URL into the files to fetch. Hugging Face has no per-model
/// archives, so those entries use an `hf-…:<base url>` form naming a file set.
pub fn remote_files(model_id: &str, url: &str) -> Result<Vec<RemoteFile>> {
    let file = |name: &str, url: String| RemoteFile {
        name: name.to_string(),
        url,
    };
    let under = |base: &str, names: &[&str]| -> Vec<RemoteFile> {
        names
            .iter()
            .map(|name| file(name, format!("{base}/{name}")))
            .collect()
    };

    if let Some(base) = url.strip_prefix("hf-dir:") {
        let revision = MOONSHINE_TOKENIZER_REVISIONS
            .iter()
            .find(|(id, _)| *id == model_id)
            .map(|(_, revision)| *revision)
            .with_context(|| format!("No tokenizer known for {model_id}"))?;
        let mut files = under(base, &["encoder_model.onnx", "decoder_model_merged.onnx"]);
        files.push(file(
            "tokenizer.json",
            format!(
                "https://huggingface.co/moonshine-ai/{model_id}/resolve/{revision}/tokenizer.json"
            ),
        ));
        return Ok(files);
    }
    if let Some(base) = url.strip_prefix("hf-ctc:") {
        return Ok(under(base, &["model.onnx", "vocab.json"]));
    }
    if let Some(base) = url.strip_prefix("hf-lid:") {
        return Ok(under(base, &["ecapa.int8pc.onnx", "labels.txt"]));
    }

    let name = url.rsplit('/').next().unwrap_or(url);
    Ok(vec![file(name, url.to_string())])
}

/// Files an engine needs in its model directory. Each entry lists the accepted
/// alternatives. Mirrors what the engines open at load time.
fn required_files(engine: &EngineType) -> &'static [&'static [&'static str]] {
    match engine {
        EngineType::Parakeet => &[
            &["encoder-model.int8.onnx", "encoder-model.onnx"],
            &["decoder_joint-model.int8.onnx", "decoder_joint-model.onnx"],
            &["nemo128.onnx"],
            &["vocab.txt"],
        ],
        EngineType::Moonshine => &[
            &["encoder_model.onnx"],
            &["decoder_model_merged.onnx"],
            &["tokenizer.json"],
        ],
        EngineType::MoonshineStreaming => &[
            &["frontend.ort", "frontend.onnx"],
            &["encoder.ort", "encoder.onnx"],
            &["adapter.ort", "adapter.onnx"],
            &["cross_kv.ort", "cross_kv.onnx"],
            &["decoder_kv.ort", "decoder_kv.onnx"],
            &["streaming_config.json"],
            &["tokenizer.bin"],
        ],
        EngineType::SenseVoice => &[&["model.int8.onnx", "model.onnx"], &["tokens.txt"]],
        EngineType::IndicConformer => &[&["model.onnx"], &["vocab.json"]],
        EngineType::LanguageId => &[&["ecapa.int8pc.onnx"], &["labels.txt"]],
        // Single-file models.
        EngineType::Whisper | EngineType::GigaAM => &[],
    }
}

fn is_nonempty_file(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() > 0)
}

/// The first missing file of a model directory, if any.
fn missing_file(engine: &EngineType, dir: &Path) -> Option<&'static str> {
    required_files(engine)
        .iter()
        .find(|names| !names.iter().any(|name| is_nonempty_file(&dir.join(name))))
        .map(|names| names[0])
}

/// Whether a model is complete on disk, so a half-unpacked directory is never
/// reported as installed.
pub fn is_installed(engine: &EngineType, path: &Path, is_directory: bool) -> bool {
    if is_directory {
        path.is_dir() && missing_file(engine, path).is_none()
    } else {
        is_nonempty_file(path)
    }
}

/// Delete a file or directory tree; missing is fine.
pub fn remove_path(path: &Path) -> std::io::Result<()> {
    let result = match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(e) => Err(e),
    };
    match result {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Move a complete model directory into place, replacing an incomplete one.
pub fn install_directory(engine: &EngineType, from: &Path, to: &Path) -> Result<()> {
    if let Some(name) = missing_file(engine, from) {
        anyhow::bail!("Downloaded model is incomplete: {name} is missing");
    }
    remove_path(to)?;
    fs::rename(from, to).with_context(|| format!("Could not move model to {}", to.display()))
}

/// Unpack a `.tar.gz` model into `work_dir`, check it, then move it to `target`.
/// Nothing appears at `target` unless the model is complete.
pub fn install_archive(
    engine: &EngineType,
    archive: &Path,
    work_dir: &Path,
    target: &Path,
) -> Result<()> {
    remove_path(work_dir)?;
    fs::create_dir_all(work_dir)?;
    let result = unpack(archive, work_dir)
        .context("Could not unpack model archive")
        .and_then(|()| {
            let root = find_model_root(engine, work_dir)?;
            install_directory(engine, &root, target)
        });
    let _ = remove_path(work_dir);
    result
}

fn unpack(archive: &Path, into: &Path) -> Result<()> {
    let mut archive = tar::Archive::new(GzDecoder::new(fs::File::open(archive)?));
    for entry in archive.entries()? {
        let mut entry = entry?;
        // macOS metadata files ("._model.onnx") that ended up in the archives.
        let is_metadata = entry
            .path()?
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with("._"));
        if !is_metadata {
            entry.unpack_in(into)?;
        }
    }
    Ok(())
}

/// The archives hold one top-level directory, whose name need not match ours.
fn find_model_root(engine: &EngineType, work_dir: &Path) -> Result<PathBuf> {
    let mut candidates = vec![work_dir.to_path_buf()];
    for entry in fs::read_dir(work_dir)? {
        let path = entry?.path();
        if path.is_dir() {
            candidates.push(path);
        }
    }
    candidates
        .into_iter()
        .find(|dir| missing_file(engine, dir).is_none())
        .context("Model archive does not contain the expected files")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::TempDir;

    const FILES: &[&str] = &[
        "encoder-model.int8.onnx",
        "decoder_joint-model.int8.onnx",
        "nemo128.onnx",
        "vocab.txt",
    ];

    fn write_archive(path: &Path, root: &str, names: &[&str]) {
        let gz = flate2::write::GzEncoder::new(
            fs::File::create(path).unwrap(),
            flate2::Compression::fast(),
        );
        let mut tar = tar::Builder::new(gz);
        for name in names {
            let mut header = tar::Header::new_gnu();
            header.set_size(4);
            header.set_mode(0o644);
            tar.append_data(&mut header, format!("{root}/{name}"), &b"data"[..])
                .unwrap();
        }
        tar.into_inner().unwrap().finish().unwrap();
    }

    #[test]
    fn archive_is_installed_only_when_complete() {
        let dir = TempDir::new("archive");
        let (archive, work, target) = (dir.join("a.tgz"), dir.join("work"), dir.join("model"));

        // Another model's directory must never be mistaken for this one.
        let sibling = dir.join("model-v2");
        fs::create_dir_all(&sibling).unwrap();
        fs::write(sibling.join("vocab.txt"), "x").unwrap();

        write_archive(&archive, "other-name", &FILES[..2]);
        assert!(install_archive(&EngineType::Parakeet, &archive, &work, &target).is_err());
        assert!(!target.exists() && !work.exists() && sibling.exists());

        let mut names = FILES.to_vec();
        names.push("._vocab.txt");
        write_archive(&archive, "other-name", &names);
        install_archive(&EngineType::Parakeet, &archive, &work, &target).unwrap();
        assert!(is_installed(&EngineType::Parakeet, &target, true));
        assert!(!target.join("._vocab.txt").exists());
        assert!(!work.exists() && sibling.exists());
    }

    #[test]
    fn interrupted_extract_is_not_installed() {
        let dir = TempDir::new("interrupted");
        let (archive, work, target) = (dir.join("a.tgz"), dir.join("work"), dir.join("model"));

        // Left behind by an older version that unpacked straight into place.
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("vocab.txt"), "x").unwrap();
        fs::write(target.join("nemo128.onnx"), "").unwrap();
        assert!(!is_installed(&EngineType::Parakeet, &target, true));

        // A truncated archive fails and leaves nothing half-done.
        write_archive(&archive, "m", FILES);
        let bytes = fs::read(&archive).unwrap();
        fs::write(&archive, &bytes[..bytes.len() / 2]).unwrap();
        assert!(install_archive(&EngineType::Parakeet, &archive, &work, &target).is_err());
        assert!(!work.exists());

        // A good one replaces the incomplete directory.
        fs::write(&archive, &bytes).unwrap();
        install_archive(&EngineType::Parakeet, &archive, &work, &target).unwrap();
        assert!(is_installed(&EngineType::Parakeet, &target, true));
    }

    #[test]
    fn checksums_are_well_formed_and_unambiguous() {
        for (suffix, sha256) in CHECKSUMS {
            assert_eq!(sha256.len(), 64, "{suffix}");
            assert!(sha256.bytes().all(|b| b.is_ascii_hexdigit()), "{suffix}");
            let matching = CHECKSUMS.iter().filter(|(s, _)| suffix.ends_with(s));
            assert_eq!(matching.count(), 1, "{suffix} matches more than one entry");
        }
        assert_eq!(checksum("https://example.com/unknown.bin"), None);
    }
}
