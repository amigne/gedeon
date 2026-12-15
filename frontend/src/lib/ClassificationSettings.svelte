<script lang="ts">
	// Classement automatique (F-64) : auto-confirmation, niveaux de l'IA, échantillon
	// « à contrôler », taux d'erreur mesurés et garde-fou (administrateurs).
	import { api, errorMessage, formatDate } from './api';
	import { catalog } from './catalog.svelte';
	import { ask } from './dialog.svelte';

	interface Settings {
		auto_confirm: boolean;
		threshold: number;
		gap: number;
		ai_high: number;
		ai_medium: number;
		ai_low: number;
		sample_full: number;
		sample_mid_until: number;
		sample_mid_rate: number;
		sample_rate: number;
		guard_errors: number;
		sampling_since: string;
		suspended_at: string | null;
		conf_arrival: number;
		conf_qr: number;
		conf_import: number;
		conf_text: number;
	}
	interface Rate {
		key: string;
		field_id: string | null;
		checks: number;
		errors: number;
	}
	interface Stats {
		drawn: number;
		rate: number;
		checks: number;
		errors: number;
		recent_checks: number;
		recent_errors: number;
		by_field: Rate[];
		by_level: Rate[];
		pending: number;
		sampling_since: string;
		suspended_at: string | null;
	}

	let data = $state<Settings | null>(null);
	let form = $state<Omit<Settings, 'sampling_since' | 'suspended_at'> | null>(null);
	let stats = $state<Stats | null>(null);
	let error = $state('');
	let notice = $state('');
	let busy = $state(false);

	function fill(s: Settings) {
		data = s;
		const { sampling_since: _since, suspended_at: _suspended, ...rest } = s;
		form = { ...rest };
	}

	async function loadStats() {
		try {
			stats = await api.get<Stats>('/settings/classification/stats');
		} catch (e) {
			error = errorMessage(e);
		}
	}

	$effect(() => {
		api
			.get<Settings>('/settings/classification')
			.then(fill)
			.catch((e) => (error = errorMessage(e)));
		loadStats();
		catalog.load();
	});

	async function save(e: SubmitEvent) {
		e.preventDefault();
		if (!form) return;
		error = '';
		notice = '';
		busy = true;
		try {
			const body = Object.fromEntries(
				Object.entries(form).map(([k, v]) => [k, typeof v === 'boolean' ? v : Number(v)])
			);
			fill(await api.put<Settings>('/settings/classification', body));
			notice = 'Réglages enregistrés.';
			loadStats();
		} catch (e) {
			error = errorMessage(e);
		} finally {
			busy = false;
		}
	}

	async function resume() {
		const ok = await ask({
			title: 'Reprendre l’auto-confirmation ?',
			message:
				'Les documents qui remplissent les conditions redeviennent auto-confirmés. Les paliers de l’échantillon repartent du début : les prochains documents sont tous contrôlés. L’action est inscrite au journal.',
			confirmLabel: 'Reprendre'
		});
		if (!ok) return;
		error = '';
		try {
			fill(await api.post<Settings>('/settings/classification/resume', {}));
			notice = 'Auto-confirmation reprise.';
			loadStats();
		} catch (e) {
			error = errorMessage(e);
		}
	}

	const FIELDS: Record<string, string> = {
		category: 'Catégorie',
		correspondent: 'Correspondant',
		date: 'Date',
		tags: 'Étiquettes'
	};
	const LEVELS: Record<string, string> = { high: 'élevé', medium: 'moyen', low: 'faible' };
	const fieldLabel = (r: Rate) =>
		r.key === 'custom' ? (r.field_id && catalog.field(r.field_id)?.name) || 'Champ supprimé' : FIELDS[r.key] || r.key;
	const pct = (errors: number, checks: number) =>
		checks ? `${((100 * errors) / checks).toLocaleString('fr-CH', { maximumFractionDigits: 1 })} %` : '—';
	let tier = $derived.by(() => {
		if (!stats || !data) return '';
		if (stats.drawn < data.sample_full) return `tous les documents (${stats.drawn} sur ${data.sample_full})`;
		if (stats.drawn < data.sample_mid_until)
			return `${data.sample_mid_rate} % des documents (${stats.drawn} sur ${data.sample_mid_until})`;
		return `${data.sample_rate} % des documents, en permanence`;
	});
</script>

<p class="muted">
	Chaque valeur d’un document est retenue parmi ses valeurs candidates (saisies, sources d’arrivée, Gedeon, IA). Un
	document dont toutes les valeurs du minimum sont sûres est auto-confirmé ; une part tirée au sort passe « à contrôler »
	pour mesurer le taux d’erreur réel.
</p>
{#if error}<p class="error">{error}</p>{/if}
{#if notice}<p class="success">{notice}</p>{/if}

{#if data?.suspended_at}
	<div class="card warning">
		<p>
			<strong>Auto-confirmation suspendue</strong> depuis le {formatDate(data.suspended_at)} : trop d’erreurs parmi les
			derniers contrôles. Tous les documents attendent une validation humaine.
		</p>
		<button type="button" onclick={resume}>Reprendre l’auto-confirmation</button>
	</div>
{/if}

{#if form}
	<form class="card" onsubmit={save}>
		<h2>Auto-confirmation</h2>
		<label class="inline"
			><input type="checkbox" bind:checked={form.auto_confirm} /> Auto-confirmer les documents dont le minimum est sûr</label
		>
		<div class="grid2">
			<label
				>Seuil (%)
				<input type="number" min="50" max="100" bind:value={form.threshold} required />
			</label>
			<label
				>Avance sur la deuxième valeur (points)
				<input type="number" min="0" max="100" bind:value={form.gap} required />
			</label>
		</div>
		<h2>Confiances des sources</h2>
		<div class="grid3">
			<label
				>Étiquette de la source d’arrivée (%)
				<input type="number" min="0" max="100" bind:value={form.conf_arrival} required />
			</label>
			<label>QR-facture (%) <input type="number" min="0" max="100" bind:value={form.conf_qr} required /></label>
			<label
				>Import et migration (%)
				<input type="number" min="0" max="100" bind:value={form.conf_import} required />
			</label>
			<label
				>Gedeon : nom, date, semblables, habitude (%)
				<input type="number" min="0" max="100" bind:value={form.conf_text} required />
			</label>
		</div>
		<p class="muted small">
			Une valeur saisie ou validée par un humain est toujours à 100 % et finale. La confiance d’une règle se règle sur
			la règle elle-même. Un changement s’applique aux candidats des documents non confirmés, puis l’état est recalculé.
		</p>
		<h2>Niveaux de l’IA</h2>
		<div class="grid3">
			<label>Élevé (%) <input type="number" min="0" max="100" bind:value={form.ai_high} required /></label>
			<label>Moyen (%) <input type="number" min="0" max="100" bind:value={form.ai_medium} required /></label>
			<label>Faible (%) <input type="number" min="0" max="100" bind:value={form.ai_low} required /></label>
		</div>
		<h2>Échantillon « à contrôler »</h2>
		<div class="grid3">
			<label
				>Tous les documents jusqu’à (contrôles)
				<input type="number" min="0" bind:value={form.sample_full} required />
			</label>
			<label
				>Puis une part de (%)
				<input type="number" min="0" max="100" bind:value={form.sample_mid_rate} required />
			</label>
			<label
				>jusqu’à (contrôles)
				<input type="number" min="0" bind:value={form.sample_mid_until} required />
			</label>
		</div>
		<div class="grid3">
			<label
				>Ensuite, en permanence (%)
				<input type="number" min="0" max="100" bind:value={form.sample_rate} required />
			</label>
			<label
				>Garde-fou : erreurs tolérées (%)
				<input type="number" min="0" max="100" bind:value={form.guard_errors} required />
			</label>
		</div>
		<p class="muted small">
			Les paliers repartent du début à chaque activation de l’auto-confirmation et à chaque reprise. Au-delà des erreurs
			tolérées sur les 100 derniers contrôles, l’auto-confirmation est suspendue et les administrateurs sont prévenus.
		</p>
		<button disabled={busy}>Enregistrer</button>
	</form>
{/if}

{#if stats}
	<div class="card table-wrap">
		<h2>Mesures</h2>
		<p>
			Palier en cours : {tier}. Contrôles validés : {stats.checks}, dont {stats.errors} avec au moins une correction ({pct(
				stats.errors,
				stats.checks
			)}). Sur les {stats.recent_checks} derniers : {pct(stats.recent_errors, stats.recent_checks)}. À contrôler : {stats.pending}
			{stats.pending > 1 ? 'documents' : 'document'}.
		</p>
		{#if stats.by_field.length}
			<table>
				<thead><tr><th>Champ</th><th class="num">Contrôles</th><th class="num">Erreurs</th><th class="num">Taux</th></tr></thead>
				<tbody>
					{#each stats.by_field as r (r.key + (r.field_id ?? ''))}
						<tr>
							<td>{fieldLabel(r)}</td>
							<td class="num">{r.checks}</td>
							<td class="num">{r.errors}</td>
							<td class="num">{pct(r.errors, r.checks)}</td>
						</tr>
					{/each}
				</tbody>
			</table>
		{/if}
		{#if stats.by_level.length}
			<table>
				<thead
					><tr><th>Niveau de l’IA</th><th class="num">Valeurs</th><th class="num">Erreurs</th><th class="num">Taux</th></tr
					></thead
				>
				<tbody>
					{#each stats.by_level as r (r.key)}
						<tr>
							<td>{LEVELS[r.key] ?? r.key}</td>
							<td class="num">{r.checks}</td>
							<td class="num">{r.errors}</td>
							<td class="num">{pct(r.errors, r.checks)}</td>
						</tr>
					{/each}
				</tbody>
			</table>
		{/if}
		{#if !stats.checks}<p class="muted">Aucun contrôle validé pour l’instant.</p>{/if}
	</div>
{/if}

<style>
	.small {
		font-size: 0.85rem;
	}
	.inline {
		display: inline-flex;
		align-items: center;
		gap: 0.4rem;
		font-weight: normal;
	}
	.num {
		text-align: right;
		white-space: nowrap;
	}
	.warning {
		border-left: 4px solid var(--warning, #c80);
	}
	.grid3 {
		display: grid;
		grid-template-columns: repeat(auto-fit, minmax(12rem, 1fr));
		gap: 0 1rem;
	}
</style>
