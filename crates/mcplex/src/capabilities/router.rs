#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Capability {
    Clipboard,
    Audio,
}

impl Capability {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "clipboard" => Some(Self::Clipboard),
            "audio" => Some(Self::Audio),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RouteMode {
    #[default]
    Client,
    Server,
    Bridged,
}

impl RouteMode {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "client" => Some(Self::Client),
            "server" => Some(Self::Server),
            "bridged" => Some(Self::Bridged),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct CapabilityRouter {
    clipboard: RouteMode,
    audio: RouteMode,
}

impl CapabilityRouter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set(&mut self, capability: Capability, mode: RouteMode) {
        match capability {
            Capability::Clipboard => self.clipboard = mode,
            Capability::Audio => self.audio = mode,
        }
    }

    pub fn get(&self, capability: Capability) -> RouteMode {
        match capability {
            Capability::Clipboard => self.clipboard,
            Capability::Audio => self.audio,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes_are_independent() {
        let mut router = CapabilityRouter::new();
        assert_eq!(router.get(Capability::Clipboard), RouteMode::Client);
        assert_eq!(router.get(Capability::Audio), RouteMode::Client);

        router.set(Capability::Clipboard, RouteMode::Server);
        router.set(Capability::Audio, RouteMode::Bridged);

        assert_eq!(router.get(Capability::Clipboard), RouteMode::Server);
        assert_eq!(router.get(Capability::Audio), RouteMode::Bridged);
    }

    #[test]
    fn parses_wire_names() {
        assert_eq!(Capability::parse("clipboard"), Some(Capability::Clipboard));
        assert_eq!(Capability::parse("audio"), Some(Capability::Audio));
        assert_eq!(Capability::parse("video"), None);
        assert_eq!(RouteMode::parse("bridged"), Some(RouteMode::Bridged));
        assert_eq!(RouteMode::parse("local"), None);
    }
}
