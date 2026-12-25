#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GameLib {
    Il2Cpp,
    CriWare,
    Native,
}

pub(crate) fn classify(filename: &str) -> Option<GameLib> {
    if filename.ends_with("libil2cpp.so") {
        Some(GameLib::Il2Cpp)
    } else if filename.ends_with("libcri_ware_unity.so") {
        Some(GameLib::CriWare)
    } else if filename.to_lowercase().contains("libnative.so") {
        Some(GameLib::Native)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_the_game_libraries_by_path_or_name() {
        let base = "/data/app/~~a==/com.example-b==/lib/arm64/";
        assert_eq!(classify(&format!("{base}libil2cpp.so")), Some(GameLib::Il2Cpp));
        assert_eq!(classify("libcri_ware_unity.so"), Some(GameLib::CriWare));
        assert_eq!(classify(&format!("{base}libNative.so")), Some(GameLib::Native));
    }

    #[test]
    fn ignores_other_libraries() {
        assert_eq!(classify("libunity.so"), None);
        assert_eq!(classify("libil2cpp.so.bak"), None);
        assert_eq!(classify("/system/lib64/libc.so"), None);
    }
}
