//! Tiny argument parser: `--flag`, `--key value`, `--key=value`, positionals.
//! Unknown options are rejected so typos never pass silently.

#[derive(Debug, Default)]
pub struct Args {
    pub positional: Vec<String>,
    flags: Vec<String>,
    opts: Vec<(String, String)>,
}

impl Args {
    pub fn parse<I>(items: I, flags: &[&str], opts: &[&str]) -> Result<Args, String>
    where
        I: IntoIterator<Item = String>,
    {
        let mut out = Args::default();
        let mut it = items.into_iter();
        while let Some(a) = it.next() {
            if let Some(body) = a.strip_prefix("--") {
                let (name, inline) = match body.split_once('=') {
                    Some((n, v)) => (n.to_string(), Some(v.to_string())),
                    None => (body.to_string(), None),
                };
                if flags.contains(&name.as_str()) {
                    if inline.is_some() {
                        return Err(format!("--{} does not take a value", name));
                    }
                    out.flags.push(name);
                } else if opts.contains(&name.as_str()) {
                    let v = match inline {
                        Some(v) => v,
                        None => it
                            .next()
                            .ok_or_else(|| format!("--{} needs a value", name))?,
                    };
                    out.opts.push((name, v));
                } else {
                    return Err(format!("unknown option --{}", name));
                }
            } else {
                out.positional.push(a);
            }
        }
        Ok(out)
    }

    pub fn flag(&self, name: &str) -> bool {
        self.flags.iter().any(|f| f == name)
    }

    pub fn opt(&self, name: &str) -> Option<&str> {
        self.opts
            .iter()
            .rev()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    pub fn opt_u64(&self, name: &str) -> Result<Option<u64>, String> {
        match self.opt(name) {
            None => Ok(None),
            Some(v) => v
                .parse::<u64>()
                .map(Some)
                .map_err(|_| format!("--{} expects a whole number, got '{}'", name, v)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(xs: &[&str]) -> Vec<String> {
        xs.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parses_all_forms() {
        let a = Args::parse(
            v(&["run", "--once", "--interval", "500", "--low-mb=200"]),
            &["once"],
            &["interval", "low-mb"],
        )
        .unwrap();
        assert_eq!(a.positional, vec!["run"]);
        assert!(a.flag("once"));
        assert_eq!(a.opt_u64("interval").unwrap(), Some(500));
        assert_eq!(a.opt_u64("low-mb").unwrap(), Some(200));
    }

    #[test]
    fn rejects_unknown_and_missing() {
        assert!(Args::parse(v(&["--nope"]), &[], &[]).is_err());
        assert!(Args::parse(v(&["--interval"]), &[], &["interval"]).is_err());
        assert!(Args::parse(v(&["--once=1"]), &["once"], &[]).is_err());
        let a = Args::parse(v(&["--n", "x"]), &[], &["n"]).unwrap();
        assert!(a.opt_u64("n").is_err());
    }
}
