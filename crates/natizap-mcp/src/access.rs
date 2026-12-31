//! What the user lets agents do, kept in a small text file of `key=value`
//! lines so it reads back across versions.

/// What agents connected over MCP may do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Access {
    /// Agents may use natizap at all. Off until the user turns it on: it
    /// hands over their messages.
    pub agents: bool,
    /// Agents may send messages, not only read them.
    pub sending: bool,
    /// The local HTTP bridge serves the same tools on
    /// 127.0.0.1, token required (fix511). Off by default.
    pub http: bool,
}

impl Default for Access {
    fn default() -> Self {
        Self {
            agents: false,
            sending: false, // fix554: agents read-only until user allows sending
            http: false,
        }
    }
}

impl Access {
    /// Reads the file's `text`. Unknown lines are skipped, and missing ones
    /// keep their default.
    pub(crate) fn parse(text: &str) -> Self {
        let mut access = Self::default();
        for (key, value) in text
            .lines()
            .filter_map(|line| line.split_once('='))
            .map(|(key, value)| (key.trim(), value.trim()))
        {
            let on = match value {
                "on" => true,
                "off" => false,
                _ => continue,
            };
            match key {
                "agents" => access.agents = on,
                "sending" => access.sending = on,
                "http" => access.http = on,
                _ => {}
            }
        }
        access
    }

    /// The file's text.
    pub(crate) fn format(self) -> String {
        let on = |on: bool| if on { "on" } else { "off" };
        format!(
            "agents={}\nsending={}\nhttp={}\n",
            on(self.agents),
            on(self.sending),
            on(self.http)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_back_what_it_wrote_and_starts_closed() {
        let access = Access {
            agents: true,
            sending: false,
            http: true,
        };
        assert_eq!(Access::parse(&access.format()), access);
        assert!(!Access::parse("").agents);
        assert!(!Access::parse("").sending);
        assert!(!Access::parse("agents=maybe\nfuture=on").agents);
    }
}
