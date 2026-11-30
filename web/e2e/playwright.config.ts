import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { type Socket, createServer } from 'node:net';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { defineConfig, devices } from '@playwright/test';

import { LIVE_MODEL, SERVICE, startFakeModel } from './fake-model';
import {
  ACCOUNTS,
  APP,
  CONNECTIONS,
  CONNECTIONS_WEBKIT,
  CONSUMER,
  FIRST_RUN,
  GLAVE_BIN,
  HERE,
  HERE_WEBKIT,
  LIFELINE,
  LIVE,
  LIVE_MODEL_URL,
  PASSKEYS,
  PASSKEYS_ORIGIN,
  PUSH,
  SHARED,
  SHARED_WEBKIT,
  SHOWCASE,
  type Site,
  TEST_SERVER,
} from './support';

/** The folders the run made in the system's temporary folder ({@link temporary}). */
const made: string[] = [];

// Removed when the run exits. By then each glave that writes to them has ended: when the tests
// end, and when the run is interrupted (SIGINT), Playwright sends each server's process group
// SIGKILL and waits for it to close before the run exits. A run killed outright can remove
// nothing. Its workers, which read this file again, made none, and remove none.
process.on('exit', () => {
  for (const folder of made) {
    rmSync(folder, { recursive: true, force: true });
  }
});

/** A new folder in the system's temporary folder, named from `prefix`, gone when the run exits. */
function temporary(prefix: string): string {
  const folder = mkdtempSync(join(tmpdir(), prefix));
  made.push(folder);
  return folder;
}

/**
 * A home of its own for the glave of `site`, with `settings` as its config.toml, so the tests
 * touch nothing of the person's: made once, in the run that starts the servers, whose workers
 * read this file again with its variable set, and removed when that run exits.
 */
function home(site: Site, settings?: string, services?: object): string {
  const kept = process.env[site.home];
  if (kept !== undefined) {
    return kept;
  }
  const folder = temporary('glave-e2e-');
  if (settings !== undefined) {
    writeFileSync(join(folder, 'config.toml'), settings);
  }
  if (services !== undefined) {
    writeFileSync(join(folder, 'mcp.json'), JSON.stringify({ mcpServers: services }));
  }
  process.env[site.home] = folder;
  return folder;
}

/**
 * The socket every glave the run starts is handed (`GLAVE_LIFELINE`), so they end when the run
 * does, however it ends, killed outright included (#558): each glave connects and waits, and
 * the connections close when the run that listens ends. Made once, in the run that starts the
 * servers, which alone listens, and removed when that run exits; its workers read its path
 * again from the variable.
 */
function lifeline(): string {
  const kept = process.env[LIFELINE];
  if (kept !== undefined) {
    return kept;
  }
  const path = join(temporary('glave-e2e-lifeline-'), 'lifeline');
  const held: Socket[] = [];
  // Neither the listener nor a connection keeps the run from ending.
  createServer((connection) => {
    connection.unref();
    held.push(connection);
  })
    .listen(path)
    .unref();
  process.env[LIFELINE] = path;
  return path;
}

/**
 * What each glave the run starts is handed: the run's lifeline, a search key with, in place of
 * the search service, an address nothing listens on (the discard port), so web search is on and
 * no test reaches the service, and no key of the server's own at any maker nor a stand-in for
 * one (a variable left empty is unset), so none reaches a maker whatever the shell holds.
 */
const tied = {
  GLAVE_LIFELINE: lifeline(),
  GLAVE_SEARCH_KEY: 'e2e-search-key',
  GLAVE_SEARCH_URL: 'http://127.0.0.1:9/res/v1/web/search',
  GLAVE_ANTHROPIC_KEY: '',
  GLAVE_OPENAI_KEY: '',
  GLAVE_DEEPINFRA_KEY: '',
  GLAVE_GOOGLE_KEY: '',
  GLAVE_ANTHROPIC_URL: '',
  GLAVE_OPENAI_URL: '',
  GLAVE_DEEPINFRA_URL: '',
  GLAVE_GOOGLE_URL: '',
};

/**
 * The fake model service the live glave asks, started once, in the run that starts the servers,
 * on a port the system picks; its workers read its address again from the variable.
 */
const liveModel = process.env[LIVE_MODEL_URL] ?? (await startFakeModel());
process.env[LIVE_MODEL_URL] = liveModel;

/**
 * What glave serves: the app on a model the fake API names, Glaze's showcase, the app on a
 * glave with nothing set up, for the first run against the real server, the app on another,
 * for a person's whole journey on their own computer, the app on a real
 * glave with a model, to connect accounts to, the app on a real glave reached from elsewhere
 * at a public origin, to sign in to with passkeys, the app on real glaves reached here alone,
 * to make passkeys on this computer, the app on a real glave whose model is a fake service,
 * with a service of its own that asks the person things, and which asks before commands run, to
 * follow a thread from two tabs, the app on real
 * glaves whose person has a service of their own to sign in to, and the app on a real glave
 * that keeps the browser notifications are turned on in.
 */
const SITES: readonly {
  site: Site;
  web: string;
  env: Record<string, string>;
}[] = [
  {
    site: APP,
    web: 'dist/app/browser',
    env: { ...tied, GLAVE_HOME: home(APP), GLAVE_MODEL: 'e2e' },
  },
  {
    site: SHOWCASE,
    web: 'dist/showcase/browser',
    env: { ...tied, GLAVE_HOME: home(SHOWCASE), GLAVE_MODEL: 'e2e' },
  },
  {
    site: FIRST_RUN,
    web: 'dist/app/browser',
    env: { ...tied, GLAVE_HOME: home(FIRST_RUN), GLAVE_MODEL: '' },
  },
  {
    site: CONSUMER,
    web: 'dist/app/browser',
    env: { ...tied, GLAVE_HOME: home(CONSUMER), GLAVE_MODEL: '' },
  },
  {
    site: ACCOUNTS,
    web: 'dist/app/browser',
    env: { ...tied, GLAVE_HOME: home(ACCOUNTS), GLAVE_MODEL: 'e2e' },
  },
  ...[HERE, HERE_WEBKIT, CONNECTIONS, CONNECTIONS_WEBKIT, PUSH].map((site) => ({
    site,
    web: 'dist/app/browser',
    env: { ...tied, GLAVE_HOME: home(site), GLAVE_MODEL: 'e2e' },
  })),
  {
    site: PASSKEYS,
    web: 'dist/app/browser',
    env: {
      ...tied,
      GLAVE_HOME: home(PASSKEYS, `[serve]\norigin = "${PASSKEYS_ORIGIN}"\n`),
      GLAVE_MODEL: 'e2e',
    },
  },
  // At this computer's localhost, at whichever port the system gives it, as every other
  // glave here: an origin that names no port follows the one glave serves at.
  ...[SHARED, SHARED_WEBKIT].map((site) => ({
    site,
    web: 'dist/app/browser',
    env: {
      ...tied,
      GLAVE_HOME: home(site, '[serve]\norigin = "http://localhost"\n'),
      GLAVE_MODEL: 'e2e',
    },
  })),
  {
    site: LIVE,
    web: 'dist/app/browser',
    env: {
      ...tied,
      GLAVE_HOME: home(LIVE, 'permissions = "ask"\n', { [SERVICE]: { command: TEST_SERVER } }),
      GLAVE_BASE_URL: liveModel,
      GLAVE_MODEL: LIVE_MODEL,
    },
  },
];

/** The tests of how the app feels, which run alone (the `feel` project). */
const FEEL = 'feel.e2e.ts';

/**
 * Whether the run includes WebKit: always in CI and off a Mac, and on a Mac only when asked
 * (`GLAVE_E2E_WEBKIT=1`). On macOS, Playwright's headless WebKit keeps painting while the display
 * sleeps, and its GPU processes grew to several GB each until the Mac ran out of memory (#757).
 * CI's WebKit runs on Linux, with the same layout engine.
 */
const WEBKIT =
  process.env['CI'] !== undefined ||
  process.platform !== 'darwin' ||
  process.env['GLAVE_E2E_WEBKIT'] === '1';

/**
 * End-to-end smoke tests: the production builds (`npm run build`, `npm run build:showcase`)
 * served by the real `glave serve --http --web`, with glave's own Content Security Policy and
 * headers, in Chromium and in WebKit, Safari's engine, headless (WebKit on a Mac only when
 * asked, above). Every test runs in both, so a
 * screen Safari alone gets wrong fails here first; the few that skip WebKit say why. The
 * session API's calls are answered by each test's fake (fake-api.ts), so no model is needed;
 * the first run's are the real server's, with a fake model service (first-run.e2e.ts). Build
 * glave first (`cargo build -p glave`); `cargo xtask ci` does.
 */
export default defineConfig({
  testDir: '.',
  testMatch: '*.e2e.ts',
  fullyParallel: true,
  // As many at once as GLAVE_TEST_THREADS says (`cargo xtask ci` sets it on a laptop), else
  // Playwright's own choice.
  workers: Number(process.env['GLAVE_TEST_THREADS']) || undefined,
  forbidOnly: process.env['CI'] !== undefined,
  retries: 0,
  // Time limits are guards against a hang, not speed limits, as for the unit tests
  // (vitest.config.mjs) and nextest: a page that answers in a second on an idle machine can
  // take twenty on a laptop busy with other builds. A test gets 3 minutes, each expectation 30 s.
  timeout: 180_000,
  expect: { timeout: 30_000 },
  reporter: [['list']],
  use: {
    // Read in the workers, which start once every glave has said where it serves.
    baseURL: process.env[APP.address],
    trace: 'retain-on-failure',
  },
  projects: [
    { name: 'chromium', use: { ...devices['Desktop Chrome'] }, testIgnore: [FEEL] },
    ...(WEBKIT
      ? [
          {
            name: 'webkit',
            use: { ...devices['Desktop Safari'] },
            // These three change a real glave (its first model, a connected account, an app
            // connected), which the Chromium run owns: run twice, they would race on its state.
            // How the app feels only Chromium reports.
            testIgnore: ['first-run.e2e.ts', 'accounts.e2e.ts', 'suggestions.e2e.ts', FEEL],
          },
        ]
      : []),
    // How the app feels is timed in wall-clock milliseconds, which other browsers drawing at
    // the same moment stretch: four tests at once triple a page's time to paint, eight busy
    // CPU loops barely change it (#934). So these run one at a time, once every other
    // project of the run has finished, with no other browser beside them. CI runs each
    // browser in a job of its own (ci.yml), these in Chromium's.
    {
      name: 'feel',
      use: { ...devices['Desktop Chrome'] },
      testMatch: FEEL,
      workers: 1,
      dependencies:
        WEBKIT && process.env['CI'] === undefined ? ['chromium', 'webkit'] : ['chromium'],
    },
  ],
  // Each glave listens on a port the system picks (port 0), so two runs on one machine, such as
  // two `cargo xtask ci` side by side, never meet. It is ready once it says where it serves,
  // and Playwright keeps that address in the site's variable, which the workers inherit. The
  // whole line, to its end: Playwright matches what has come so far after each piece of output,
  // and glave's error output is written in pieces, so without the end a line read only to
  // `http://127.0.0.` would be taken for an address (127.0.0.0, port 80).
  webServer: SITES.map(({ site, web, env }) => ({
    command: `"${GLAVE_BIN}" serve --http 0 --web ${web}`,
    wait: {
      stderr: new RegExp(`serving the session API on (?<${site.address}>http://\\S+)\\n`, 'u'),
    },
    cwd: '..',
    env,
  })),
});
