import { defineConfig, devices } from '@playwright/test';

// Instance à tester : démarrée par scripts/e2e.sh (pile Docker éphémère).
const baseURL = process.env.GEDEON_E2E_URL ?? 'http://127.0.0.1:8099';

export default defineConfig({
	testDir: './tests',
	// Les scénarios partagent une même instance : exécution en série.
	workers: 1,
	fullyParallel: false,
	retries: 0,
	timeout: 120_000,
	expect: { timeout: 15_000 },
	reporter: [['list']],
	use: {
		baseURL,
		locale: 'fr-CH',
		timezoneId: 'Europe/Zurich',
		trace: 'retain-on-failure'
	},
	projects: [{ name: 'chromium', use: { ...devices['Desktop Chrome'] } }]
});
