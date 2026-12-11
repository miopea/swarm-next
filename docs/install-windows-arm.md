# Swarm on a Windows laptop with an ARM processor

This page takes a Windows laptop with an ARM processor, such as a Snapdragon
X, from nothing to a Swarm worker running a task. Swarm runs inside WSL there,
as Linux on ARM (`aarch64`). Swarm publishes an ARM build, and the usual
install command picks it by itself.

Everything a worker runs has to be an ARM build too. WSL on an ARM laptop
cannot run Intel Linux programs. A tool copied from an Intel machine fails
with `cannot execute binary file: Exec format error`. Step 3 checks each tool
before Swarm depends on it.

[install.md](install.md) covers the rest of the install: what it puts on your
machine, updating, and what to do when it does not work.

## 1. WSL, with systemd

In PowerShell on Windows, install Ubuntu if you have no distribution yet:

```
wsl --install -d Ubuntu
```

Then, inside Ubuntu:

```
uname -m
```

It prints `aarch64`. Anything else means this shell is not ARM Linux, and the
rest of this page does not apply.

Swarm runs as systemd user services, so WSL needs systemd on:

```
systemctl --user status
```

If that says systemd is not running, follow [On WSL](install.md#on-wsl) and
come back.

Then install the commands Swarm and the checks below use:

```
sudo apt update && sudo apt install -y sqlite3 curl file
```

## 2. Install the tools a worker uses

Install each one from inside Ubuntu, the way its own instructions say. Each
installer picks the ARM build for an ARM machine.

| Tool | One way to install it |
| --- | --- |
| Node | [nvm](https://github.com/nvm-sh/nvm), then `nvm install --lts` |
| Claude Code | `curl -fsSL https://claude.ai/install.sh \| bash`, then run `claude` once to sign in |
| Codex | `npm install -g @openai/codex`, then run `codex` once to sign in |
| 1Password CLI | 1Password's instructions for Linux, using their apt repository |
| Playwright browsers | `npx playwright install --with-deps chromium` |

You need at least one of Claude Code and Codex for a worker to start. The
others are what workers commonly reach for.

## 3. Confirm each is an ARM build

```
uname -m
node -p process.arch
for tool in claude node op; do printf '%s:' "$tool"; file -bL "$(command -v "$tool")" | cut -d, -f2; done
codex_home=$(dirname "$(dirname "$(readlink -f "$(command -v codex)")")")
find "$codex_home" -path '*/bin/codex' -type f -exec file -b {} \; | cut -d, -f2
find ~/.cache/ms-playwright -maxdepth 3 -type f \( -name chrome -o -name chrome-headless-shell -o -name headless_shell \) -exec file -b {} \; | cut -d, -f2 | sort | uniq -c
```

On an ARM laptop, expect:

```
aarch64
arm64
claude: ARM aarch64
node: ARM aarch64
op: ARM aarch64
 ARM aarch64
      2  ARM aarch64
```

How to read it:

- **Codex** prints the one line after `op`. That is the program the `codex`
  command starts. The count on the last line is how many Playwright browsers
  are installed, and every one should say `ARM aarch64`.
- **`x86-64` anywhere** means an Intel copy. Install that tool again from inside
  Ubuntu.
- **`claude:` followed by text rather than `ARM aarch64`** means Claude Code
  was installed with npm, so it runs on Node. Then the `node:` line is the one
  that counts.
- **A missing line** means that tool is not installed.

Then confirm each one runs:

```
claude --version
codex --version
op --version
npx playwright --version
```

Each prints a version. An `Exec format error` here means that tool is an Intel
build, whatever step 2 did.

## 4. Install Swarm

```
curl -fsSL https://raw.githubusercontent.com/miopea/swarm-next/main/install.sh | sh
```

It asks you to choose a sign-in token. Press Enter on its own to have one
generated. It ends with:

```
Swarm X.Y.Z is healthy at http://127.0.0.1:8766/health
```

`X.Y.Z` is the current release. Confirm you have the ARM build:

```
cat ~/.local/lib/swarm/current/PLATFORM
file -b ~/.local/lib/swarm/current/bin/* | cut -d, -f2
```

Expect:

```
linux-aarch64
 ARM aarch64
 ARM aarch64
 ARM aarch64
```

If the installer says `this machine is Linux/x86_64`, the shell is not ARM
Linux. Go back to step 1.

## 5. Start a worker

1. Open **http://127.0.0.1:8766** in a browser on Windows. Sign in with your
   token. If it was generated, read it back with
   `sed -n 's/^SWARM_OPERATOR_TOKEN=//p' ~/.config/swarm/swarm.env`.
2. **Settings → Crew**: add a worker with a name and a repository path inside
   Ubuntu, such as a repository you cloned under `~/swarm-workspaces`.
3. **Workers**: press **Wake worker** on it. Its terminal opens in the browser
   and Claude Code or Codex starts in it.
4. **Tasks**: write a task for it, such as "Run `uname -m` and
   `node -p process.arch`, and tell me what they print", and assign it to the
   worker.

The worker receives the task in its terminal and answers `aarch64` and
`arm64`. That shows the worker itself runs as an ARM program, not only your
shell.

## What to report back

If you are testing an ARM release for Swarm's developers, send:

- the output of steps 3 and 4;
- the version line the installer printed;
- what the worker answered in step 5.

If any step failed, send its exact error.
