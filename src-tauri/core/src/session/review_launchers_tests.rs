use super::super::shell::segments;
use super::*;

/// The program that does the work in `command`, and what the words before it
/// say, one `kind value` or `Means option` each.
fn taken_apart(command: &str) -> (String, Vec<String>) {
    let segments = segments(command);
    let words = &segments[0].words;
    let launch = launch(words).expect("a program");
    let says = launch.says.iter().filter_map(|said| {
        let value = said.value.as_deref().unwrap_or_default();
        Some(match said.means {
            Means::Nothing => return None,
            Means::With(kind) => format!("{kind} {value}"),
            means if value.is_empty() => format!("{means:?} {}", said.option),
            means if said.option.is_empty() => format!("{means:?} {value}"),
            means => format!("{means:?} {} {value}", said.option),
        })
    });
    let program = launch.script.map_or(launch.program.join(" "), String::from);
    (program, says.collect())
}

#[test]
fn the_program_that_does_the_work() {
    for (command, program) in [
        ("npm test", "npm test"),
        ("npx vitest run", "vitest run"),
        ("npx -y -p node@18 jest", "jest"),
        ("npx --prefix web vitest run", "vitest run"),
        ("npm exec -w web -- jest a.test.js", "jest a.test.js"),
        ("pnpm --filter web exec vitest", "vitest"),
        ("yarn dlx jest", "jest"),
        ("npx -c 'npm test'", "npm test"),
        ("python -m pytest -q", "pytest -q"),
        ("python3 -Im pytest", "pytest"),
        ("python3 tests/run.py", "python3 tests/run.py"),
        ("uv run --with x pytest", "pytest"),
        ("uv run python -m pytest", "pytest"),
        ("uv tool run ruff check", "ruff check"),
        ("uv pip install pytest", "uv pip install pytest"),
        ("poetry -C api run pytest", "pytest"),
        ("conda run -n py39 pytest", "pytest"),
        ("coverage run -m pytest", "pytest"),
        ("coverage run --source app manage.py test", "manage.py test"),
        ("bundle --gemfile=gemfiles/7.gemfile exec rspec", "rspec"),
        ("rustup run nightly cargo test", "cargo test"),
        ("docker compose exec -T app pytest -q", "pytest -q"),
        ("docker run --rm -v .:/app node:22 npm test", "npm test"),
        ("kubectl exec pod/api -n dev -- pytest", "pytest"),
        ("nix develop -c cargo test", "cargo test"),
        ("nix-shell --run 'make test'", "make test"),
        ("devbox run -- pytest", "pytest"),
        ("devbox run test", "devbox run test"),
        ("mise exec node@22 -- npm test", "npm test"),
        ("direnv exec . npm test", "npm test"),
        ("dotenv -e .env.test -- vitest run", "vitest run"),
        ("aws-vault exec dev -- pytest", "pytest"),
        ("sops exec-env secrets.yaml 'npm test'", "npm test"),
        ("firebase emulators:exec --only auth 'npm test'", "npm test"),
        ("flock /tmp/lock npm test", "npm test"),
        ("xargs -n1 pytest", "pytest"),
        ("find . -name '*.test.sh' -exec bash {} ;", "bash {}"),
        ("sudo -E env CI=1 npm test", "npm test"),
        ("rtk test npm test", "npm test"),
        ("rtk npm test", "npm test"),
        // A script of the project, not a tool: that is what runs.
        ("pdm run test", "pdm run test"),
        ("pdm run pytest", "pytest"),
        ("sail test", "sail test"),
        // Not known, but what it starts is.
        ("queue run --lane b -- npm test", "npm test"),
        ("retry 3 npm test", "npm test"),
        ("retry -t 3 -- npm test", "npm test"),
        ("valgrind --leak-check=full ./test", "./test"),
        ("script -q /dev/null npm test", "npm test"),
        ("script -qec 'npm test' /dev/null", "npm test"),
        ("bash scripts/with-db.sh npm test", "npm test"),
        (
            "node scripts/with-server.js -- npx playwright test",
            "playwright test",
        ),
        ("later 3 echo done", "later 3 echo done"),
        ("packages add vitest", "packages add vitest"),
        (
            "git commit -m 'npm test' -- a.js",
            "git commit -m npm test -- a.js",
        ),
        ("my-notes -- write this down", "my-notes -- write this down"),
    ] {
        assert_eq!(taken_apart(command).0, program, "{command}");
    }
}

#[test]
fn what_starts_a_run_says() {
    for (command, says) in [
        ("npm test", &[][..]),
        ("python3 -m pytest", &[]),
        ("python3.9 -m pytest", &["python 3.9"]),
        ("pypy3 -m pytest", &["python pypy3"]),
        ("uv run --python 3.9 pytest", &["python 3.9"]),
        ("uv run pytest", &[]),
        (
            "uv run --with django==5.0 pytest",
            &["Needs --with django==5.0"],
        ),
        ("npx jest@27", &["tool 27"]),
        ("npx -p node@18 jest", &["Needs -p node@18"]),
        ("/opt/py39/bin/pytest", &["path /opt/py39"]),
        (".venv/bin/pytest", &[]),
        ("node_modules/.bin/vitest run", &[]),
        ("conda run -n py39 pytest", &["environment py39"]),
        ("nvm exec 18 npm test", &["node 18"]),
        ("TZ=UTC npm test", &["Sets TZ=UTC"]),
        ("env -u CI npm test", &["Sets CI="]),
        ("env -i npm test", &["Other env -i"]),
        ("sudo npm test", &["Other sudo"]),
        (
            "docker exec -e CI=1 app npm test",
            &["Sets -e CI=1", "Other app"],
        ),
        (
            "c8 --check-coverage npm test",
            &["More --check-coverage", "More c8"],
        ),
        ("retry 3 npm test", &["Setting 3", "Less retry"]),
        ("python3 -Im pytest", &["Setting -I"]),
        (
            "sops exec-env secrets.yaml 'npm test'",
            &["environment sops exec-env secrets.yaml"],
        ),
        (
            "queue run --lane b -- npm test",
            &["Other queue run --lane b --"],
        ),
    ] {
        assert_eq!(taken_apart(command).1, says, "{command}");
    }
}

#[test]
fn what_a_command_leaves_set() {
    for (command, says) in [
        ("export CI=1 TZ=UTC", &["Sets CI=1", "Sets TZ=UTC"][..]),
        ("unset CI", &["Sets CI="]),
        ("source .venv/bin/activate", &[]),
        (". ~/envs/py39/bin/activate", &["environment ~/envs/py39"]),
        ("source ~/.nvm/nvm.sh", &[]),
        ("nvm use 18", &["node 18"]),
        ("conda activate py39", &["environment py39"]),
        ("sdk use java 17", &["Needs java@17"]),
        ("rustup default nightly", &["rust nightly"]),
        ("uv sync --python 3.9", &["python 3.9"]),
        ("uv venv -p 3.12 .venv", &["python 3.12"]),
        ("uv sync --frozen", &[]),
        (". ./env.sh", &["Setting source ./env.sh"]),
        ("echo done", &[]),
    ] {
        let set = leaves_set(&segments(command)[0].words);
        let set = set.iter().map(|said| match said.means {
            Means::With(kind) => format!("{kind} {}", said.value.as_deref().unwrap_or_default()),
            means if said.option.is_empty() => {
                format!("{means:?} {}", said.value.as_deref().unwrap_or_default())
            }
            means => format!("{means:?} {}", said.option),
        });
        assert_eq!(set.collect::<Vec<_>>(), says, "{command}");
    }
}

/// The files of this computer that a container has as they are, and where in
/// them the program starts.
#[test]
fn what_a_container_has() {
    let home = Path::new("/Users/me");
    for (command, has, starts_at) in [
        ("docker run app npm test", &[][..], None),
        ("docker run -v .:/app app npm test", &["/work"][..], None),
        (
            "docker run -v .:/app -w /app/web node npm test",
            &["/work"],
            Some("/work/web"),
        ),
        (
            "docker run --volume=./:/app --workdir=/app node npm test",
            &["/work"],
            Some("/work"),
        ),
        (
            "podman run --mount type=bind,src=.,dst=/app -w /app node npm test",
            &["/work"],
            Some("/work"),
        ),
        (
            "docker run -v ~/.npm:/root/.npm -v ./web:/app app npm test",
            &["/Users/me/.npm", "/work/web"],
            None,
        ),
        // The program does not see it, or it is no folder of this computer.
        (
            "docker run -v ~/.npm:/root/.npm -w /app app npm test",
            &[],
            None,
        ),
        ("docker run -v cache:/app/cache app npm test", &[], None),
        // It started before, with what is not in this command.
        ("docker compose exec -w /app web npm test", &[], None),
    ] {
        let segments = segments(command);
        let launch = launch(&segments[0].words).unwrap();
        let container = launch.container.expect(command);
        let folder = Some(Path::new("/work"));
        let has: Vec<PathBuf> = has.iter().map(PathBuf::from).collect();
        assert_eq!(container.has(folder, Some(home)), has, "{command}");
        let found = container.starts_at(folder, Some(home));
        assert_eq!(found, starts_at.map(PathBuf::from), "{command}");
    }
}

#[test]
fn versions() {
    for (package, name, version) in [
        ("node@18", "node", Some("18")),
        ("django==5.0", "django", Some("5.0")),
        ("@scope/pkg@1", "@scope/pkg", Some("1")),
        ("pytest", "pytest", None),
        ("pytest[testing]", "pytest", None),
    ] {
        assert_eq!(split_version(package), (name, version));
    }
    for (path, own) in [
        ("$PATH:/x/bin", "/x/bin"),
        ("/opt/node18/bin:$PATH", "/opt/node18/bin"),
        ("node_modules/.bin:$PATH", ""),
        ("/usr/local/bin:/usr/bin:$PATH", ""),
    ] {
        assert_eq!(folders_on_path(path), own, "{path}");
    }
}
