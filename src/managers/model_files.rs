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
pub const TINYASR_URL: &str =
    "https://huggingface.co/TelegramMessenger/TinyASR/resolve/0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239/models";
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
    // TinyASR
    ("/am.tzf.gz", "51a75b6df8bdc1b1d220015c5a9849499dfe63b8e1c59b7e9d4fa5777f6bb827"),
    ("/ar.tzf.gz", "ab77dcb6a17fd2b4b0d0ecf1534f6b1147ab28dbabcd6e5a4c4340bdd5eeb4e3"),
    ("/be.tzf.gz", "550c75a2e67f7d9a8f9a294a30d174ea3d4e6823035ce7905581f034c406f744"),
    ("/bg-sr-hr-bs-sl-mk.tzf.gz", "5a0818f88129b4ca15a6e5684901329a056661d9b8b8025d69ac8bb242d9d189"),
    ("/bn.tzf.gz", "acf676cdf33b97072f83224a5af7af105f1a4d86d7e448b6a4afc5d387cba791"),
    ("/el.tzf.gz", "d3f8672c1908d2bcc34c92ee33b32ea89deea0c0e94559b923d5b4a7f3cc2361"),
    ("/en-es-it-pt.tzf.gz", "7f2dcfcf16abd076769291aff538afa48ae08697c1ec69b90c7b9896f28b2e20"),
    ("/en-fa.tzf.gz", "026ec5da9f9eede7619f2c18e1fe2766a389dd6368f998572d2edc7cb9e36411"),
    ("/en-km.tzf.gz", "3c967ecf85208ef859f8610084df306b844f01a82f072aeda1413f960774d590"),
    ("/en-ru-uk.tzf.gz", "5215d4e6c90b9c119f1267862d83833ba5b6ea9c28c5df4ebefe4265e26f2f53"),
    ("/fa.tzf.gz", "88dce8f9af55e337f325834222808017fe5764a35e5a8ac52375b4779808e71f"),
    ("/fr-de.tzf.gz", "bad824503ae2250abab9004e36e863746e540209e01200a2294314e185a6b226"),
    ("/gu-bn-pa-si-or-as.tzf.gz", "5199fb8981ed019731d7baa1b078043607814b9c10ee76f0ef741a4583d9c83d"),
    ("/he.tzf.gz", "dcda824d137c690816796803af6dfccaab82beb3a1d9387e446803b12aa2d365"),
    ("/hi-mr-ur.tzf.gz", "e3e961db0dfb0fc7508b70015280a1e7aae97d5a458840ca08b7d475e59a94ed"),
    ("/hu-fi-et.tzf.gz", "1a9748a89206e1dd0d34111d36e9c26e6ce81118da9258287601adcaaebca353"),
    ("/id-ms.tzf.gz", "5f4dc3a9a59b4ffbac3dfcef3cbd487c1859cb3967f38c1400e7a85230ae7eac"),
    ("/ja.tzf.gz", "a45ae9ceefd835f445129186d305162ee40a2c7603b2c8bd762e4a51cbb303d7"),
    ("/ka-hy.tzf.gz", "28977ea8f4dae34968e1bc8f717dc8c34773fdbad97e5991c4fa369e22e5d73b"),
    ("/kk-ky.tzf.gz", "9af0bc3bb49824d7c5e02a9f81118b19d5d8984af75479a8ab18e8e0ccc7bd12"),
    ("/ko.tzf.gz", "90628502ceb88b0d06f7d47a0d01f2a2c5be7ff5df940050c8a58837396a24f0"),
    ("/ku.tzf.gz", "142e1985f19571e75761fecd7d40d27d67f6c21090e4245cdebbb28205b08ae8"),
    ("/lt-lv.tzf.gz", "908d833e27a77289c20ff114b9567e45836d33eb7b79af037df649906b7d6991"),
    ("/mn.tzf.gz", "4ad0c074a4996f2e7de27a96504b5967fb53dc218b1c701c7c7b34d87f50f295"),
    ("/my.tzf.gz", "d0deec7b8c745e5f66424c3b98e745d300b0c5f881372a040216dfcbdffda7ce"),
    ("/nl-sv-no-da-is-af.tzf.gz", "f3953e13b986071c11fc333ae6d9ca973fc0a67e9364fb5203e4ac7082e8d234"),
    ("/pl-cs-sk.tzf.gz", "66ecf9a7b787e9dc77e8b1eb56357e38f309101ea8c531825b34961f8da891fd"),
    ("/ro-sq.tzf.gz", "3ded1e7a2330cf38ebabbf1521d90f91ab6f3c32fbf01be009910fc190546d91"),
    ("/ta-te-kn-ml.tzf.gz", "650a602c38c3472f0edc7aed79419fa059dc1b8887dc2e49e2333503add04853"),
    ("/tg.tzf.gz", "362f72d70df36b7c7dfeb78b440165d2c3035468dcb39eed0997aa371ebe2f69"),
    ("/th-lo.tzf.gz", "0293cfe94a3a344c308365e348570427d6436f7bcc737da961d69eedc4c2b7d8"),
    ("/tk.tzf.gz", "17c8a03f92f6a80f3d20536fea81b685b8fe801f7b2226c767cf0f27fb27c967"),
    ("/tr-az.tzf.gz", "8c24de3262e4615cb0734a32be7ebf9e48eaddf60d9a9bfd4f95d16bb0691a78"),
    ("/tt-ba.tzf.gz", "3417ec872ce7cd9fff0935534a01d788d05b66d5c3e1b6c84f2b46d020442052"),
    ("/uz.tzf.gz", "28593eb4d94907077162a508c3953913e25ee1ae7e1c49888812e86e4a955546"),
    ("/vi.tzf.gz", "57435cb0ccc03aabd571b15fe550dcb5474f7abc75d4e7f541aaa7d5cf6d25fe"),
    ("/yue.tzf.gz", "8e7cce5aed5c546930259bb7f0eb5073b72194c2a403775b5b30e00c32fec29e"),
    ("/zh.tzf.gz", "533cd1ccf30fc6f4e0308dfa81f80f0323bacc51a927c1850a24e7a8e176bb59"),
    ("/silero_vad.onnx.gz", "4f4fd094f7d05a852d037c5c190c91fd2c0b87047f4f788da63ad7322e7fbc13"),
    ("/tinylid.bin.gz", "40237963d6012b31ac8a62a3efe887f0a1a1a07ed6dd99bf0b3e48b739029876"),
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
    if let Some(pack) = url.strip_prefix("hf-tzf:") {
        let mut files = vec![file("model.tzf.gz", pack.to_string())];
        files.extend(under(
            TINYASR_URL,
            &["silero_vad.onnx.gz", "tinylid.bin.gz"],
        ));
        return Ok(files);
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
        EngineType::TinyAsr => &[
            &["model.tzf.gz"],
            &["silero_vad.onnx.gz"],
            &["tinylid.bin.gz"],
        ],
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
