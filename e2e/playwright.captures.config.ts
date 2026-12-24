import { defineConfig, devices } from '@playwright/test';

// Captures d'écran de la documentation utilisateur (docs/users/README.md), prises par
// scripts/captures.sh sur une pile éphémère remplie de données fictives.
export default defineConfig({
	testDir: './captures',
	workers: 1,
	retries: 0,
	maxFailures: 1,
	timeout: 240_000,
	expect: { timeout: 10_000 },
	reporter: [['list']],
	outputDir: 'test-results/captures',
	use: {
		...devices['Desktop Chrome'],
		// Chromium complet : la version réduite n'affiche pas les PDF.
		channel: 'chromium',
		actionTimeout: 10_000,
		baseURL: process.env.GEDEON_E2E_URL ?? 'http://127.0.0.1:8099',
		viewport: { width: 1200, height: 800 },
		timezoneId: 'Europe/Zurich'
	}
});
