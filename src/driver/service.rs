//! `"service"` in `fogu.json` and `--service`: the program as a service of the system. For Linux, `fogu --compile`
//! writes the systemd unit. The commands that Fogu 0.8 puts in the executable (`app install`) do not exist.

use super::json::Json;

#[derive(Debug, Default, PartialEq)]
pub struct Service {
    pub name: String,
    display_name: Option<String>,
    description: Option<String>,
    manual: bool,
    args: Vec<String>,
    /// Seconds that the program has to end.
    stop_timeout: u64,
}

const KEYS: &str = "name, displayName, description, startType, args, stopTimeout, log";

impl Service {
    /// `true` is the usual settings for a program with this name; an object changes them.
    pub fn read(json: &Json, program: &str) -> Result<Option<Service>, String> {
        let mut s = Service { name: program.to_string(), stop_timeout: 20, ..Service::default() };
        let all = match json {
            Json::Null | Json::Bool(false) => return Ok(None),
            Json::Bool(true) => return Ok(Some(s)),
            Json::Object(all) => all,
            _ => return Err(format!("\"service\" must be true or an object ({KEYS})")),
        };
        for (key, value) in all {
            match (key.as_str(), value) {
                ("log", Json::Text(_)) | (_, Json::Null) => {} // only on Windows: here the journal has it
                ("args", Json::List(items)) => {
                    let args = items.iter().map(|a| a.text().map(String::from)).collect::<Option<_>>();
                    s.args = args.ok_or("\"args\", in \"service\", must be a list of texts")?;
                }
                ("stopTimeout", Json::Number(n)) => {
                    let seconds = n.parse().ok().filter(|n| (1..=3600).contains(n));
                    s.stop_timeout = seconds.ok_or("\"stopTimeout\", in \"service\", must be from 1 to 3600 seconds")?;
                }
                (key, Json::Text(text)) => s.set(key, text)?,
                (key, _) => return Err(format!("\"{key}\", in \"service\", has an invalid value ({KEYS})")),
            }
        }
        Ok(Some(s))
    }

    /// A setting that is a text; the options of the command line too.
    pub fn set(&mut self, key: &str, text: &str) -> Result<(), String> {
        match key {
            // it becomes the name of a file
            "name" if text.is_empty() || text.starts_with('.') || !text.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) => {
                return Err(format!("invalid service name '{text}': letters, digits, '-', '_' and '.' only"));
            }
            "name" => self.name = text.to_string(),
            "displayName" => self.display_name = Some(text.to_string()),
            "description" => self.description = Some(text.to_string()),
            "startType" => {
                self.manual = match text.to_ascii_lowercase().as_str() {
                    "auto" | "automatic" | "delayed" | "delayed-auto" => false,
                    "manual" | "demand" => true,
                    _ => return Err(format!("unknown start type '{text}' of a service (auto, manual, delayed)")),
                }
            }
            _ => return Err(format!("unknown key \"{key}\" in \"service\" ({KEYS})")),
        }
        Ok(())
    }

    /// The systemd unit of `file`, which goes to `/opt/<name>`.
    pub fn unit(&self, file: &str) -> String {
        let folder = format!("/opt/{}", self.name);
        let command = std::iter::once(&format!("{folder}/{file}")).chain(&self.args).map(|a| quoted(a)).collect::<Vec<_>>().join(" ");
        let description = self.description.as_ref().or(self.display_name.as_ref()).unwrap_or(&self.name).replace(['\n', '\r'], " ");
        let install = if self.manual { "" } else { "\n[Install]\nWantedBy=multi-user.target\n" };
        let start = if self.manual { "start" } else { "enable --now" };
        format!(
            "# Copy {file} to {folder}/ and this file to /etc/systemd/system/, then:\n\
             #   sudo systemctl daemon-reload && sudo systemctl {start} {name}\n\
             [Unit]\nDescription={description}\nAfter=network-online.target\nWants=network-online.target\n\n\
             [Service]\nType=simple\nExecStart={command}\nWorkingDirectory={folder}\nRestart=on-failure\nRestartSec=5\n\
             KillSignal=SIGTERM\nTimeoutStopSec={seconds}\n{install}",
            name = self.name,
            seconds = self.stop_timeout,
        )
    }
}

/// An argument in `ExecStart`.
fn quoted(text: &str) -> String {
    let text = text.replace('%', "%%").replace('$', "$$");
    if !text.is_empty() && !text.contains(|c: char| c.is_whitespace() || "\"'\\;".contains(c)) {
        return text;
    }
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings() {
        let read = |text: &str| Service::read(&Json::parse(text).unwrap(), "app");
        assert_eq!(read("false"), Ok(None));
        let unit = read("true").unwrap().unwrap().unit("app-linux-x64");
        assert!(unit.contains("Description=app\n") && unit.contains("ExecStart=/opt/app/app-linux-x64\n") && unit.contains("WantedBy"), "{unit}");
        let s = read(r#"{"name": "web", "displayName": "Web", "startType": "manual", "args": ["--port", "80 80", "5%"], "stopTimeout": 5, "log": "a"}"#);
        let unit = s.unwrap().unwrap().unit("app");
        assert!(unit.contains("ExecStart=/opt/web/app --port \"80 80\" 5%%\n") && unit.contains("Description=Web\n"), "{unit}");
        assert!(unit.contains("TimeoutStopSec=5\n") && !unit.contains("WantedBy"), "{unit}");
        for (text, message) in [
            ("1", "must be true or an object"),
            (r#"{"nam": "x"}"#, "unknown key \"nam\""),
            (r#"{"name": "../x"}"#, "invalid service name"),
            (r#"{"name": 1}"#, "\"name\", in \"service\", has an invalid value"),
            (r#"{"args": [1]}"#, "must be a list of texts"),
            (r#"{"stopTimeout": 0}"#, "from 1 to 3600"),
            (r#"{"startType": "never"}"#, "unknown start type"),
        ] {
            assert!(read(text).unwrap_err().contains(message), "{text}");
        }
    }
}
