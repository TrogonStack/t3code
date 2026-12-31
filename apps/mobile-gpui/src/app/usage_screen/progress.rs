use super::*;
use crate::usage_data::Provider;

/// Where one environment is in answering the current window.
enum Phase {
    Inactive,
    Loading,
    Stale,
    Partway(Vec<Provider>),
    Ready,
}

fn phase(state: &State, env: &Environment) -> Phase {
    let Some(reading) = state.reading(env.id) else {
        return Phase::Inactive;
    };
    if env.status != Status::Connected || !env.access.diagnostics || reading.error.is_some() {
        return Phase::Inactive;
    }
    let report = state.report(env.id);
    match (reading.pending, report) {
        (_, None) => Phase::Loading,
        (None, Some(_)) => Phase::Ready,
        (Some(pending), Some(report)) => {
            if report.updating.is_empty() || (pending.read == UsageRead::Fresh && !pending.wait) {
                Phase::Stale
            } else {
                Phase::Partway(report.updating.clone())
            }
        }
    }
}

impl App {
    fn usage_phases(&self) -> Vec<(&Environment, Phase)> {
        self.usage_environments()
            .map(|env| (env, phase(&self.usage, env)))
            .filter(|(_, phase)| !matches!(phase, Phase::Inactive))
            .collect()
    }

    /// Saved totals stay readable but dimmed until a first environment answers.
    pub(super) fn usage_dimmed(&self) -> bool {
        let phases = self.usage_phases();
        phases.iter().any(|(_, p)| matches!(p, Phase::Stale))
            && !phases
                .iter()
                .any(|(_, p)| matches!(p, Phase::Partway(_) | Phase::Ready))
    }

    fn updating_providers(&self, providers: &[Provider]) -> Option<String> {
        match providers {
            [] => None,
            [provider] => Some(
                self.local("Updating {provider}…")
                    .replace("{provider}", parts::provider_label(*provider)),
            ),
            _ => Some(
                self.local("Updating {count} providers…")
                    .replace("{count}", &providers.len().to_string()),
            ),
        }
    }

    pub(super) fn usage_updating_label(&self) -> Option<String> {
        let phases = self.usage_phases();
        let waiting: Vec<_> = phases
            .iter()
            .filter(|(_, p)| matches!(p, Phase::Loading | Phase::Stale))
            .map(|(env, _)| env)
            .collect();
        match waiting.as_slice() {
            [] => {
                let mut providers = Vec::new();
                for (_, phase) in &phases {
                    if let Phase::Partway(updating) = phase {
                        for provider in updating {
                            if !providers.contains(provider) {
                                providers.push(*provider);
                            }
                        }
                    }
                }
                self.updating_providers(&providers)
            }
            _ if phases.len() == 1 => Some(self.local("Updating…")),
            [env] => Some(
                self.local("Updating {environment}…")
                    .replace("{environment}", thread_filters::name(env)),
            ),
            _ => Some(
                self.local("Updating {count} environments…")
                    .replace("{count}", &waiting.len().to_string()),
            ),
        }
    }

    pub(super) fn usage_scanning(&self) -> bool {
        self.usage_phases()
            .iter()
            .any(|(_, phase)| matches!(phase, Phase::Loading))
    }

    pub(super) fn usage_error(&self, env: &Environment) -> Option<String> {
        if env.status == Status::Connected && !env.access.diagnostics {
            return Some(
                self.local("This connection does not have access to diagnostics and usage."),
            );
        }
        if matches!(env.status, Status::Failed(_)) && self.usage.report(env.id).is_none() {
            return Some(self.local("This environment is not connected."));
        }
        let message = self.usage.reading(env.id)?.error.as_deref()?;
        Some(
            self.local(message)
                .replace("{environment}", thread_filters::name(env)),
        )
    }

    pub(super) fn usage_status(&self, env: &Environment) -> Option<String> {
        let reading = self.usage.reading(env.id)?;
        let saved = self.usage.report(env.id);
        if env.status != Status::Connected && saved.is_some() {
            return Some(self.local("Disconnected · showing saved usage"));
        }
        if let Some(error) = self.usage_error(env) {
            return Some(if saved.is_some() {
                self.local("{error} Showing saved totals.")
                    .replace("{error}", &error)
            } else {
                error
            });
        }
        if env.status != Status::Connected {
            return Some(self.local("Waiting for connection…"));
        }
        if reading.pending.is_none() {
            return Some(self.local("Usage up to date"));
        }
        Some(match phase(&self.usage, env) {
            Phase::Loading => self.local("Loading usage…"),
            Phase::Partway(providers) => self
                .updating_providers(&providers)
                .unwrap_or_else(|| self.local("Updating usage…")),
            _ => self.local("Updating usage…"),
        })
    }
}
