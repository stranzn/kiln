# Kiln

Kiln is a hardware health monitor for Linux. It records readings from your machine over time, compares how the hardware behaves now with how it behaved when tracking started (at the same CPU load), and gives each component a 0–100 score with plain-language advice when something drifts.

![Kiln dashboard showing simulated data](docs/screenshot.png)

## What it tracks

| Component | Readings | How it is scored |
|---|---|---|
| CPU thermals | CPU package temperature and CPU load, every 30 s | Temperature rise at the same load, compared with a baseline |
| Cooling | Fan speed (if the machine reports one), every 30 s | Fan slowdown, and how much hotter the CPU gets under load than at idle |
| Disk | SMART temperature, wear, power-on hours, media errors, reallocated and pending sectors, every 10 min | Latest SMART values |
| Battery | Capacity compared with design capacity, cycle count, every 10 min | Latest health % (laptops only) |

Each component gets a status: **good** (80–100), **watch** (50–79) or **act** (below 50). CPU thermals and cooling show **learning** until there are 21 days of readings: the first 14 days form the baseline and the last 7 days are compared with it. Disk and battery are scored straight away.

Kiln also includes a simulated dataset of 270 days with gradual wear built in, so you can see the analysis working without waiting weeks for real history.

## Requirements

- Linux. Kiln is developed and tested on Fedora 45 (KDE Plasma, Wayland).
- WebKitGTK 4.1 and an appindicator library for the tray icon. Most desktops already have these.
- `smartctl` from smartmontools, for disk data. Optional, but without it the disk card only shows temperature.
- To build from source: Rust 1.85 or newer, Node.js 20.19 or newer, and the development packages below.

## Setup

### 1. Install the system packages

Fedora:

```sh
sudo dnf install webkit2gtk4.1-devel openssl-devel curl wget file \
  libappindicator-gtk3-devel librsvg2-devel smartmontools
sudo dnf group install c-development
```

Debian or Ubuntu (not tested with Kiln, taken from the Tauri prerequisites):

```sh
sudo apt install libwebkit2gtk-4.1-dev build-essential curl wget file \
  libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev smartmontools
```

### 2. Install Rust and Node.js

Use your distribution's packages (`sudo dnf install rust cargo nodejs`) or [rustup](https://rustup.rs) and [Node.js](https://nodejs.org). Check the versions with `rustc --version` and `node --version`.

### 3. Install the JavaScript dependencies

From the project folder:

```sh
npm install
```

### 4. Run in development

```sh
npm run tauri dev
```

The first build takes a few minutes. Kiln opens its window and starts collecting immediately; the first readings arrive after about 30 seconds.

To start in the tray without opening the window (the way it starts at login):

```sh
npx tauri dev -- -- --minimized
```

Use `npx` here: through `npm run` one of the `--` separators is swallowed and the flag never reaches Kiln.

### 5. Build and install the app

```sh
npx tauri build --bundles rpm
sudo dnf install ./src-tauri/target/release/bundle/rpm/kiln-0.1.0-1.x86_64.rpm
```

For Debian or Ubuntu, build with `--bundles deb` and install the `.deb` from `src-tauri/target/release/bundle/deb/`. The release build takes about 4–5 minutes the first time.

The package installs `/usr/bin/kiln`, a menu entry and the icon. Launch Kiln from your application menu.

### 6. Give Kiln access to SMART data (optional)

Reading SMART data needs root. Kiln first tries plain `smartctl`, then `sudo -n smartctl`, which never prompts for a password and only succeeds if a sudoers rule allows it. Without the rule, the disk card shows temperature only and says SMART is unavailable.

Find your disk:

```sh
smartctl --scan
```

Create the rule with `visudo`, which checks the syntax before saving:

```sh
sudo visudo -f /etc/sudoers.d/kiln
```

Add one line, replacing `<user>` with your username and `<disk>` with the device from the scan (for example `nvme0` or `sda`):

```
<user> ALL=(root) NOPASSWD: /usr/sbin/smartctl --json -a /dev/<disk>
```

The rule allows only that exact read-only command. Check it works without a password:

```sh
sudo -n smartctl --json -a /dev/<disk> | head -5
```

Restart Kiln. The disk card fills in on the first collection, about 30 seconds after launch. To remove the rule later: `sudo rm /etc/sudoers.d/kiln`.

### 7. Start at login (optional)

Right-click the kiln icon in the system tray and tick **start at login**. Kiln then starts in the tray at login and collects in the background. Turn this on from the installed app rather than a development build: the entry points at whichever copy you ticked it in, and a development build cannot show its window without the dev server running.

## Using Kiln

- **Live and simulated.** The switch in the top right changes data source. The first time you open simulated, Kiln generates the dataset (about a second); **regenerate** builds a fresh one ending now. Simulated data never mixes with your real readings.
- **Background collection.** Closing the window does not stop Kiln. It keeps collecting in the tray. Use **open kiln** in the tray menu to bring the window back, and **quit kiln** to stop completely. Launching Kiln a second time opens the running copy instead of starting another.
- **Pause and resume.** Collection can be paused from the dashboard header or the tray menu.
- **Gaps.** Kiln only records while it is running. Charts show a break wherever readings are missing, and missing time does not affect the scores.
- **New machine, new baseline.** Each machine builds its own baseline. Do not copy the database between machines.

### Where the data is stored

Readings are kept in a SQLite file at:

```
~/.local/share/com.stranz.kiln/kiln.db
```

Set `KILN_DB=/path/to/file.db` before launching to use a different file, for example a scratch database for testing. Each row is one reading: a Unix timestamp in seconds, the source (`live` or `sim`), component, metric, value, and the CPU load at that moment.

## Running the tests

```sh
cd src-tauri
cargo test --lib
```

There are 20 unit tests, inline at the bottom of `db.rs`, `smart.rs`, `sim.rs`, `drift.rs` and `score.rs`. They cover storage queries, SMART parsing (including a real NVMe fixture in `src-tauri/fixtures/`), the simulator, the drift calculation, every score formula and every advice rule. They need no hardware, root access or network.

## Project layout

```
src/                      frontend (SolidJS, Tailwind)
  App.jsx                 dashboard
  Chart.jsx               SVG trend chart
  index.css               theme and fonts
src-tauri/src/            backend (Rust)
  lib.rs                  startup, plugins, window and tray wiring
  collector.rs            background collection thread
  smart.rs                smartctl reading and parsing
  battery.rs              battery health from sysfs
  db.rs                   SQLite storage
  drift.rs                load buckets, baseline and drift
  score.rs                scores and advice
  sim.rs                  simulated dataset
  commands.rs             commands the frontend calls
  tray.rs                 tray icon and menu
docs/                     technical overview, presentation, screenshot
app-icon.svg              source for the app icons
```

## Known limitations

- **Collects only while you are logged in and Kiln is running.** Sleep, shutdown and logged-out time leave gaps.
- **One disk.** Only the first disk `smartctl --scan` finds is monitored.
- **The baseline assumes the first 14 days are healthy.** Hardware that is already failing when you install Kiln becomes part of its baseline.
- **Heavy load is needed for the most useful comparisons.** If the machine is never pushed above 60 % load, there is no heavy-load baseline and the cooling score cannot be calculated without a fan sensor.
- **Room temperature is not accounted for.** A hot week can show a degree or two of drift against a cooler baseline.
- **The simulator's day and night use UTC hours**, so its idle period falls in the evening in most time zones. This does not affect the scores.
- **No automated tests for the collector thread, tray or frontend.** These were checked by hand.

## More documentation

- `docs/kiln-technical-overview.docx`: architecture, testing, bugs found during development, and the database design with a UML diagram.
- `docs/kiln-presentation.odp`: project presentation.
