use crate::client::InfisicalClient;
use crate::commands::confirm;
use crate::error::{IfpError, Result};
use crate::models::Environment;
use crate::output::{self, Format};
use crate::resolve;

pub async fn list(client: &InfisicalClient, format: Format) -> Result<()> {
    let mut projects = client.list_projects().await?;
    projects.sort_by_key(|p| p.name.to_lowercase());

    output::emit(format, &projects, || output::projects_table(&projects));
    Ok(())
}

pub async fn get(client: &InfisicalClient, query: &str, format: Format) -> Result<()> {
    let projects = client.list_projects().await?;
    let matched = resolve::project(&projects, query)?;

    // Re-fetch by id: the list route omits fields the detail route returns.
    let project = client.get_project(&matched.id).await?;

    output::emit(format, &project, || output::project_detail(&project));
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub async fn create(
    client: &InfisicalClient,
    name: &str,
    slug: Option<&str>,
    description: Option<&str>,
    project_type: &str,
    create_default_envs: bool,
    has_delete_protection: bool,
    format: Format,
) -> Result<()> {
    let project = client
        .create_project(
            name,
            slug,
            description,
            project_type,
            create_default_envs,
            has_delete_protection,
        )
        .await?;

    output::success(
        format,
        &format!("created project '{}' ({})", project.name, project.slug),
    );
    output::emit(format, &project, || output::project_detail(&project));
    Ok(())
}

pub async fn rename(
    client: &InfisicalClient,
    query: &str,
    new_name: &str,
    format: Format,
) -> Result<()> {
    let projects = client.list_projects().await?;
    let matched = resolve::project(&projects, query)?;
    let old_name = matched.name.clone();

    let project = client
        .update_project(&matched.id, Some(new_name), None, None, None)
        .await?;

    output::success(
        format,
        &format!("renamed '{}' to '{}'", old_name, project.name),
    );
    output::emit(format, &project, || {});
    Ok(())
}

pub async fn update(
    client: &InfisicalClient,
    query: &str,
    name: Option<&str>,
    slug: Option<&str>,
    description: Option<&str>,
    delete_protection: Option<bool>,
    format: Format,
) -> Result<()> {
    if name.is_none() && slug.is_none() && description.is_none() && delete_protection.is_none() {
        return Err(IfpError::NothingToUpdate(
            "pass at least one of --name, --slug, --description, \
             --delete-protection or --no-delete-protection"
                .into(),
        ));
    }

    let projects = client.list_projects().await?;
    let matched = resolve::project(&projects, query)?;

    // Changing a slug breaks anything addressing the project by it — including
    // .infisical.json files and CI config — so it is worth an explicit warning.
    if let Some(slug) = slug {
        if slug != matched.slug {
            output::warn(
                format,
                &format!(
                    "slug '{}' -> '{}': existing references to the old slug will stop resolving",
                    matched.slug, slug
                ),
            );
        }
    }

    let project = client
        .update_project(&matched.id, name, slug, description, delete_protection)
        .await?;

    output::success(format, &format!("updated project '{}'", project.name));
    output::emit(format, &project, || output::project_detail(&project));
    Ok(())
}

pub async fn delete(
    client: &InfisicalClient,
    query: &str,
    assume_yes: bool,
    format: Format,
) -> Result<()> {
    let projects = client.list_projects().await?;
    let matched = resolve::project(&projects, query)?;

    // Re-fetch by id before reading `hasDeleteProtection`. Current servers do
    // return it from the list route, but the field defaults to `false` when
    // absent, so any server or route that omits it would silently skip the
    // guard — and this guard exists to fail *before* the user confirms an
    // irreversible-sounding prompt. One extra GET is worth that.
    let project = client.get_project(&matched.id).await?;

    // Fail before the prompt rather than after it: the API rejects this and a
    // user who has already typed "y" deserves to know why it could never work.
    if project.has_delete_protection {
        return Err(IfpError::DeleteProtected(format!(
            "project '{}' has delete protection enabled. Disable it first:\n  \
             inf project update {} --no-delete-protection",
            project.name, project.slug
        )));
    }

    confirm(
        format,
        assume_yes,
        &format!(
            "Delete project '{}' ({})? This removes all of its secrets and cannot be undone.",
            project.name, project.slug
        ),
    )?;

    client.delete_project(&project.id).await?;

    output::success(format, &format!("deleted project '{}'", project.name));
    output::emit(
        format,
        &serde_json::json!({
            "deleted": true,
            "id": project.id,
            "name": project.name,
            "slug": project.slug,
        }),
        || {},
    );
    Ok(())
}

/// Which machine identities can reach this project, and with what role.
/// Answering "who has access to X" otherwise means paging through the web UI.
pub async fn identities(client: &InfisicalClient, query: &str, format: Format) -> Result<()> {
    let projects = client.list_projects().await?;
    let matched = resolve::project(&projects, query)?;
    let mut memberships = client.list_project_identities(&matched.id).await?;
    memberships.sort_by_key(|m| m.name().to_lowercase());

    // Same payload shape as `inf identity ls` — the README promises a computed
    // `role`/`id`/`name` on identity listings, and emitting the raw membership
    // here gave a caller `null` for all three.
    let payload: Vec<serde_json::Value> = memberships
        .iter()
        .map(crate::models::IdentityMembership::to_payload)
        .collect();

    output::emit(format, &payload, || {
        output::project_identities_table(&memberships)
    });
    Ok(())
}

// -- Project roles --

pub async fn role_list(client: &InfisicalClient, query: &str, format: Format) -> Result<()> {
    let projects = client.list_projects().await?;
    let project = resolve::project(&projects, query)?;
    let roles = client.list_project_roles(&project.id).await?;
    output::emit(format, &roles, || {
        let rows: Vec<Vec<String>> = roles
            .iter()
            .map(|role| vec![role.name.clone(), role.slug.clone(), role.id.clone()])
            .collect();
        output::table(&["NAME", "SLUG", "ID"], &rows);
    });
    Ok(())
}

pub async fn role_get(
    client: &InfisicalClient,
    query: &str,
    slug: &str,
    format: Format,
) -> Result<()> {
    let projects = client.list_projects().await?;
    let project = resolve::project(&projects, query)?;
    let role = client.get_project_role(&project.id, slug).await?;
    output::emit(format, &role, || output::json(&role));
    Ok(())
}

pub async fn role_create(
    client: &InfisicalClient,
    query: &str,
    name: &str,
    slug: &str,
    environment: &str,
    (secret_paths, edit): (&[String], Option<&str>),
    format: Format,
) -> Result<()> {
    if secret_paths.is_empty() || secret_paths.iter().any(|path| !path.starts_with('/')) {
        return Err(IfpError::Usage(
            "each --secret-path must start with '/'".into(),
        ));
    }
    let edit = edit
        .map(|selector| {
            selector
                .split_once(':')
                .filter(|(folder, key)| {
                    secret_paths.iter().any(|path| path == folder)
                        && !key.is_empty()
                        && key
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                })
                .ok_or_else(|| {
                    IfpError::Usage(
                        "--edit-secret requires a readable PATH:KEY with an exact key".into(),
                    )
                })
        })
        .transpose()?;
    let projects = client.list_projects().await?;
    let matched = resolve::project(&projects, query)?;
    let project = client.get_project(&matched.id).await?;
    // Permission conditions contain environment slugs, never IDs, display names,
    // or fuzzy matches. Reject a typo before creating a permanently unusable role.
    if !project
        .environments
        .iter()
        .any(|env| env.slug == environment)
    {
        return Err(IfpError::Usage(
            "--environment must be an existing exact environment slug".into(),
        ));
    }
    let role = client
        .create_secret_role(&project.id, name, slug, environment, secret_paths, edit)
        .await?;
    output::emit(format, &role, || output::json(&role));
    Ok(())
}

// -- Environments --

pub async fn env_list(client: &InfisicalClient, query: &str, format: Format) -> Result<()> {
    let projects = client.list_projects().await?;
    let matched = resolve::project(&projects, query)?;
    let project = client.get_project(&matched.id).await?;

    output::emit(format, &project.environments, || {
        let rows: Vec<Vec<String>> = project
            .environments
            .iter()
            .map(|e| vec![e.name.clone(), e.slug.clone(), e.id.clone()])
            .collect();
        output::table(&["NAME", "SLUG", "ID"], &rows);
    });
    Ok(())
}

pub async fn env_create(
    client: &InfisicalClient,
    query: &str,
    name: &str,
    slug: Option<&str>,
    format: Format,
) -> Result<()> {
    let projects = client.list_projects().await?;
    let matched = resolve::project(&projects, query)?;

    // The API requires a slug; derive a conventional one rather than making
    // the caller supply an obvious value.
    let derived;
    let slug = match slug {
        Some(slug) => slug,
        None => {
            derived = slugify(name);
            if derived.is_empty() {
                // Names with no ASCII alphanumerics — "Продакшн", "本番" —
                // cannot produce a slug. Say so instead of posting an empty
                // one and relaying whatever the API makes of it.
                return Err(IfpError::Config(format!(
                    "cannot derive a slug from '{name}': it has no ASCII letters or digits. \
                     Pass --slug explicitly"
                )));
            }
            &derived
        }
    };

    let response = client.create_environment(&matched.id, name, slug).await?;

    // The route answers {message, projectId, environment{...}}. Prefer that:
    // re-reading the project instead turned a successful create into a failure
    // whenever the follow-up read lagged, and the caller then retried into a
    // duplicate-slug rejection. Fall back to a re-read only if the envelope is
    // missing or shaped differently.
    let created = match extract_environment(&response) {
        Some(env) => env,
        None => reread_environment(client, &matched.id, slug).await?,
    };

    output::success(
        format,
        &format!(
            "created environment '{}' ({}) in project '{}'",
            created.name, created.slug, matched.name
        ),
    );
    output::emit(format, &created, || {});
    Ok(())
}

pub async fn env_update(
    client: &InfisicalClient,
    query: &str,
    env_query: &str,
    name: Option<&str>,
    slug: Option<&str>,
    format: Format,
) -> Result<()> {
    if name.is_none() && slug.is_none() {
        return Err(IfpError::NothingToUpdate("pass --name or --slug".into()));
    }

    let projects = client.list_projects().await?;
    let matched = resolve::project(&projects, query)?;
    let project = client.get_project(&matched.id).await?;
    let env = resolve::environment(&project, env_query)?;
    let env_id = env.id.clone();

    // An environment slug is part of every secret path in it, so changing one
    // breaks more references than a project slug does.
    if let Some(slug) = slug {
        if slug != env.slug {
            output::warn(
                format,
                &format!(
                    "slug '{}' -> '{}': secret paths and CI config referencing the old slug \
                     will stop resolving",
                    env.slug, slug
                ),
            );
        }
    }

    let response = client
        .update_environment(&project.id, &env_id, name, slug)
        .await?;

    // Report the new state, not `env.slug`, which echoed the value the user had
    // just replaced. The response carries it; re-read only if it does not.
    let updated = match extract_environment(&response) {
        Some(env) => env,
        None => {
            let project = client.get_project(&matched.id).await?;
            project
                .environments
                .iter()
                .find(|e| e.id == env_id)
                .cloned()
                .ok_or_else(|| IfpError::Api("environment vanished after update".into()))?
        }
    };

    output::success(format, &format!("updated environment '{}'", updated.slug));
    output::emit(format, &updated, || {});
    Ok(())
}

pub async fn env_delete(
    client: &InfisicalClient,
    query: &str,
    env_query: &str,
    assume_yes: bool,
    format: Format,
) -> Result<()> {
    let projects = client.list_projects().await?;
    let matched = resolve::project(&projects, query)?;
    let project = client.get_project(&matched.id).await?;
    let env = resolve::environment(&project, env_query)?.clone();

    confirm(
        format,
        assume_yes,
        &format!(
            "Delete environment '{}' from project '{}'? All secrets in it are removed.",
            env.slug, project.name
        ),
    )?;

    client.delete_environment(&project.id, &env.id).await?;

    output::success(format, &format!("deleted environment '{}'", env.slug));
    output::emit(
        format,
        &serde_json::json!({
            "deleted": true,
            "id": env.id,
            "name": env.name,
            "slug": env.slug,
            "projectId": project.id,
        }),
        || {},
    );
    Ok(())
}

/// Pull the environment out of a mutation response envelope.
fn extract_environment(response: &serde_json::Value) -> Option<Environment> {
    serde_json::from_value(response.get("environment")?.clone()).ok()
}

async fn reread_environment(
    client: &InfisicalClient,
    project_id: &str,
    slug: &str,
) -> Result<Environment> {
    let project = client.get_project(project_id).await?;
    project
        .environments
        .iter()
        .find(|e| e.slug == slug)
        .cloned()
        .ok_or_else(|| IfpError::Api(format!("environment '{slug}' not present after create")))
}

/// Infisical environment slugs are lowercase and hyphen-separated. Collapse
/// runs of separators so "Staging  Env" does not become "staging--env".
///
/// Non-ASCII characters are separators, not letters: "Café" derives `cafe`
/// only if the accent is already decomposed, so callers get `caf`. That is
/// lossy but valid; a name with *no* ASCII alphanumerics yields an empty
/// string, which `env_create` rejects rather than sending.
fn slugify(value: &str) -> String {
    let mut slug = String::with_capacity(value.len());
    let mut pending_hyphen = false;
    for ch in value.chars() {
        if ch.is_ascii_alphanumeric() {
            if pending_hyphen && !slug.is_empty() {
                slug.push('-');
            }
            pending_hyphen = false;
            slug.push(ch.to_ascii_lowercase());
        } else {
            pending_hyphen = true;
        }
    }
    slug
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugify_lowercases_and_hyphenates() {
        assert_eq!(slugify("Staging"), "staging");
        assert_eq!(slugify("Pre Production"), "pre-production");
    }

    #[test]
    fn slugify_collapses_runs_of_separators() {
        assert_eq!(slugify("Staging  Env"), "staging-env");
        assert_eq!(slugify("a__b--c"), "a-b-c");
    }

    #[test]
    fn slugify_trims_leading_and_trailing_separators() {
        assert_eq!(slugify("  Staging  "), "staging");
        assert_eq!(slugify("-dev-"), "dev");
    }

    #[test]
    fn slugify_drops_non_ascii_punctuation() {
        assert_eq!(slugify("QA (EU)"), "qa-eu");
    }

    #[test]
    fn slugify_yields_empty_for_names_with_no_ascii_alphanumerics() {
        // env_create turns this into an actionable error instead of posting an
        // empty slug.
        assert_eq!(slugify("Продакшн"), "");
        assert_eq!(slugify("本番"), "");
        assert_eq!(slugify("!!!"), "");
    }
}
