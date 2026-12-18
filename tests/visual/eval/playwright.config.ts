import { defineConfig, devices } from '@playwright/test';
const PORT = 4189;
export default defineConfig({
	testDir: '.',
	outputDir: '../.cache/eval-results',
	globalSetup: '../harness/global-setup.ts',
	fullyParallel: false,
	workers: 1,
	retries: 0,
	reporter: 'list',
	timeout: 120_000,
	use: {
		...devices['Desktop Chrome'],
		baseURL: `http://127.0.0.1:${PORT}`,
		headless: true,
		viewport: { width: 1440, height: 900 },
		deviceScaleFactor: 2,
		locale: 'en-US',
		timezoneId: 'UTC',
		colorScheme: 'dark',
		reducedMotion: 'reduce',
		trace: 'off',
		launchOptions: { executablePath: process.env.PW_CHROME || undefined }
	},
	projects: [{ name: 'chromium', use: { browserName: 'chromium' } }],
	webServer: {
		command: `npx vite preview --host 127.0.0.1 --port ${PORT} --strictPort`,
		cwd: '../../..',
		url: `http://127.0.0.1:${PORT}`,
		reuseExistingServer: true,
		timeout: 60_000,
		stdout: 'ignore',
		stderr: 'pipe'
	}
});
