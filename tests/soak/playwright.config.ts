import { defineConfig, devices } from '@playwright/test';

const PORT = 4181;

/**
 * Window soak (roadmap-next R3): the built frontend under a stream of
 * changing session lists for `C9_SOAK_MINUTES` (default 3), with the
 * JavaScript heap and DOM size read after each forced garbage collection.
 * Chromium, because only it reports heap size; the app's WKWebView runs the
 * same JavaScript, so a leak in app code shows here too.
 *
 *   npx playwright test -c tests/soak/playwright.config.ts
 */
export default defineConfig({
	testDir: '.',
	outputDir: './.cache/test-results',
	globalSetup: '../visual/harness/global-setup.ts',
	fullyParallel: false,
	workers: 1,
	retries: 0,
	timeout: 0,
	reporter: 'list',
	use: {
		...devices['Desktop Chrome'],
		baseURL: `http://127.0.0.1:${PORT}`,
		headless: true,
		viewport: { width: 1440, height: 900 },
		colorScheme: 'dark',
		reducedMotion: 'reduce',
		trace: 'off',
		// A Chromium other than Playwright's own, when it cannot download one.
		launchOptions: process.env.C9_SOAK_CHROMIUM ? { executablePath: process.env.C9_SOAK_CHROMIUM } : {}
	},
	projects: [{ name: 'chromium', use: { browserName: 'chromium' } }],
	webServer: {
		command: `npx vite build && npx vite preview --host 127.0.0.1 --port ${PORT} --strictPort`,
		cwd: '../..',
		url: `http://127.0.0.1:${PORT}`,
		reuseExistingServer: false,
		timeout: 180_000
	}
});
