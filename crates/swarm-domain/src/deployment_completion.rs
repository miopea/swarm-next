//! Which deployment records complete a task (ADR 0213).
//!
//! Completed means in production, in every repository. A staging slot is a
//! step before production, so a record of one never completes a task, however
//! the recorder marked its scope. The task waits in Awaiting release until its
//! worker reads production and records that.

/// Whether a deployment's environment names staging rather than production.
///
/// The environment is free text its recorder wrote, so it is read the way a
/// person reads it: of the words `production`, `prod` and `staging` in it,
/// whichever comes first says where the work is. "production and staging"
/// names production first. "web STAGING slot. Production NOT swapped" names
/// staging, and production only to say the work has not reached it. A host
/// such as `staging.example.org` names staging too.
#[must_use]
pub fn deployment_names_staging(environment: &str) -> bool {
    first_named_place(environment) == Some(Place::Staging)
}

/// Whether a deployment's environment names production: of the words
/// `production`, `prod` and `staging` in it, production comes first.
///
/// Stricter than not naming staging. A record that names neither, such as a
/// development build reloaded from a checkout, has not reached the people a
/// release is for, so it is not evidence that merged work needs no release
/// (ADR 0216).
#[must_use]
pub fn deployment_names_production(environment: &str) -> bool {
    first_named_place(environment) == Some(Place::Production)
}

#[derive(Debug, Eq, PartialEq)]
enum Place {
    Production,
    Staging,
}

/// The first of `production`, `prod` and `staging` an environment names.
fn first_named_place(environment: &str) -> Option<Place> {
    environment
        .split(|character: char| !character.is_ascii_alphanumeric())
        .find_map(|word| {
            if word.eq_ignore_ascii_case("staging") {
                Some(Place::Staging)
            } else if word.eq_ignore_ascii_case("production") || word.eq_ignore_ascii_case("prod") {
                Some(Place::Production)
            } else {
                None
            }
        })
}

/// Whether a deployment record completes its task: its recorder said it
/// delivers the whole task, and it does not name staging.
#[must_use]
pub fn deployment_completes_task(environment: &str, delivers_whole_task: bool) -> bool {
    delivers_whole_task && !deployment_names_staging(environment)
}

#[cfg(test)]
mod tests {
    use super::{deployment_completes_task, deployment_names_production, deployment_names_staging};

    #[test]
    fn the_first_place_an_environment_names_is_where_the_work_is() {
        for environment in [
            "staging",
            "Staging (staging.example.org)",
            "web STAGING slot (https://staging.example.org). Production NOT swapped",
            "staging slot only, production still e7da936",
            "package registry plus the web app's staging slot",
            "https://staging.example.org",
        ] {
            assert!(deployment_names_staging(environment), "{environment}");
        }
        for environment in [
            "production",
            "PRODUCTION (example.org) + staging",
            "production and staging, both slots",
            "prod",
            "production (example.org; no staging slot)",
            "release",
            "this hive, reloaded from the checkout",
            "main",
            "stagingless",
            "",
        ] {
            assert!(!deployment_names_staging(environment), "{environment}");
        }
    }

    /// Only a record that names production first shows merged work reached
    /// people. A development build or a bare word names nowhere.
    #[test]
    fn only_a_record_that_names_production_first_is_production() {
        for environment in [
            "production",
            "PRODUCTION (example.org) + staging",
            "prod",
            "production (example.org; no staging slot)",
        ] {
            assert!(deployment_names_production(environment), "{environment}");
        }
        for environment in [
            "staging",
            "web STAGING slot (https://staging.example.org). Production NOT swapped",
            "dev (this Hive, development build)",
            "this hive, reloaded from the checkout",
            "release",
            "main",
            "productionless",
            "",
        ] {
            assert!(!deployment_names_production(environment), "{environment}");
        }
    }

    #[test]
    fn only_a_whole_record_that_does_not_name_staging_completes_a_task() {
        assert!(deployment_completes_task("production", true));
        assert!(deployment_completes_task("release", true));
        assert!(!deployment_completes_task("production", false));
        assert!(!deployment_completes_task("staging", true));
        assert!(!deployment_completes_task("staging", false));
    }
}
