//! The models offered for captions, and how to find any model by id.
//!
//! The weights are OpenAI's (MIT), quantised to 8 bits by the whisper.cpp project (MIT), and a
//! Hinglish fine-tune of the same network by Oriserve (Apache-2.0). Every file is pinned to a
//! revision, a size and a SHA-256.

use craft_asr::transcribe::models::{self, ModelFile, ModelInfo};

/// The quick model for captions.
pub const FAST: &str = "whisper-small-q8";
/// The careful model for captions.
pub const BEST: &str = "whisper-large-v3-turbo-q8";
/// Hindi in Latin letters.
pub const HINGLISH: &str = "hinglish-apex";

/// The licence of the Hinglish model.
pub const APEX_AUTHOR: &str = "Oriserve";

macro_rules! file {
    ($repo:literal, $rev:literal, $name:literal, $as:literal, $sha:literal, $size:expr) => {
        ModelFile { name: $as, url: concat!("https://huggingface.co/", $repo, "/resolve/", $rev, "/", $name), sha256: $sha, size: $size }
    };
}

static OWN: &[ModelInfo] = &[
    ModelInfo {
        id: FAST,
        name: "Whisper small",
        multilingual: true,
        description: "Quick, for clear speech. English is good, Hindi is fair.",
        license: "MIT",
        license_url: "https://github.com/openai/whisper/blob/main/LICENSE",
        author: "OpenAI",
        source: "https://huggingface.co/ggerganov/whisper.cpp",
        repo: "ggerganov/whisper.cpp",
        revision: "5359861c739e955e79d9a303bcbc70fb988958b1",
        files: &[
            file!(
                "ggerganov/whisper.cpp",
                "5359861c739e955e79d9a303bcbc70fb988958b1",
                "ggml-small-q8_0.bin",
                "model.bin",
                "49c8fb02b65e6049d5fa6c04f81f53b867b5ec9540406812c643f177317f779f",
                264464607
            ),
            file!(
                "openai/whisper-small",
                "973afd24965f72e36ca33b3055d56a652f456b4d",
                "tokenizer.json",
                "tokenizer.json",
                "27fc476bfe7f17299480be2273fc0608e4d5a99aba2ab5dec5374b4482d1a566",
                2480466
            ),
        ],
    },
    ModelInfo {
        id: BEST,
        name: "Whisper large v3 turbo",
        multilingual: true,
        description: "The most accurate, for every language. Right for Hindi and noisy sound.",
        license: "MIT",
        license_url: "https://github.com/openai/whisper/blob/main/LICENSE",
        author: "OpenAI",
        source: "https://huggingface.co/ggerganov/whisper.cpp",
        repo: "ggerganov/whisper.cpp",
        revision: "5359861c739e955e79d9a303bcbc70fb988958b1",
        files: &[
            file!(
                "ggerganov/whisper.cpp",
                "5359861c739e955e79d9a303bcbc70fb988958b1",
                "ggml-large-v3-turbo-q8_0.bin",
                "model.bin",
                "317eb69c11673c9de1e1f0d459b253999804ec71ac4c23c17ecf5fbe24e259a1",
                874188075
            ),
            file!(
                "openai/whisper-large-v3-turbo",
                "41f01f3fe87f28c78e2fbf8b568835947dd65ed9",
                "tokenizer.json",
                "tokenizer.json",
                "297b13372ac43916285644fb9687add3cc62ee2a1adb60da3dc25cc94c1871fd",
                2710337
            ),
        ],
    },
    ModelInfo {
        id: HINGLISH,
        name: "Hindi2Hinglish Apex",
        multilingual: false,
        description: "Hindi and mixed speech written in Latin letters, the way people type it.",
        license: "Apache-2.0",
        license_url: "https://www.apache.org/licenses/LICENSE-2.0",
        author: APEX_AUTHOR,
        source: "https://huggingface.co/Oriserve/Whisper-Hindi2Hinglish-Apex",
        repo: "Oriserve/Whisper-Hindi2Hinglish-Apex",
        revision: "f3214eed20b4e4d4144e739982d911f87b9cb223",
        files: &[
            file!(
                "Oriserve/Whisper-Hindi2Hinglish-Apex",
                "f3214eed20b4e4d4144e739982d911f87b9cb223",
                "model.safetensors",
                "model.safetensors",
                "5560830fe8fa09b8cdf1b5926d0cc39a2586eadaad685d809e156432c4ebca80",
                1617825448
            ),
            file!(
                "Oriserve/Whisper-Hindi2Hinglish-Apex",
                "f3214eed20b4e4d4144e739982d911f87b9cb223",
                "tokenizer.json",
                "tokenizer.json",
                "5c1bf30c9e716e1477bedef846b01be0013daecb89e9e3ef7ab89b23c178df1b",
                3930645
            ),
        ],
    },
];

/// The model of this catalogue with `id`.
pub fn own(id: &str) -> Option<&'static ModelInfo> {
    OWN.iter().find(|m| m.id == id)
}

/// Any model by id: one of these, or one of craft-asr's.
pub fn find(id: &str) -> Option<&'static ModelInfo> {
    own(id).or_else(|| models::find(id))
}

/// Every model, craft-asr's first.
pub fn all() -> impl Iterator<Item = &'static ModelInfo> {
    models::catalogue().iter().chain(OWN)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_pinned() {
        for m in OWN {
            assert!(models::find(m.id).is_none(), "{} is already taken", m.id);
            for f in m.files {
                assert!(f.url.starts_with("https://huggingface.co/") && f.url.contains("/resolve/"), "{}", f.url);
                assert_eq!(f.sha256.len(), 64);
            }
        }
        assert!([FAST, BEST, HINGLISH].iter().all(|id| find(id).is_some()));
    }
}
