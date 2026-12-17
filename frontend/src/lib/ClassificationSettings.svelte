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
		/** Valeurs laissées vides puis remplies (hors erreurs). */
		missing: number;
	}
	interface Stats {
		drawn: number;
		rate: number;
		checks: number;
		errors: number;
		recent_checks: number;
		recent_errors: number;
		recent_by_field: Rate[];
		held: boolean;
		needed: number;
		checked_since: number;
		decisive: string[];
		guard_min: number;
		by_field: Rate[];
		by_level: Rate[];
		pending: number;
		sampling_since: string;
		suspended_at: string | null;
		suspended_reason: { field: string; checks: number; errors: number; threshold: number } | null;
	}

	/** Titre automatique d'après un modèle (issue #91). */
	interface TitleSettings {
		template: string;
		date_format: string;
		suggested: string;
		eligible: number;
	}

	let data = $state<Settings | null>(null);
	let title = $state<TitleSettings | null>(null);
	let titleForm = $state({ template: '', date_format: '' });
	let titleError = $state('');
	let titleNotice = $state('');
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
		api
			.get<TitleSettings>('/settings/title')
			.then(fillTitle)
			.catch((e) => (titleError = errorMessage(e)));
		catalog.load();
	});

	function fillTitle(t: TitleSettings) {
		title = t;
		titleForm = { template: t.template, date_format: t.date_format };
	}

	async function saveTitle(e: SubmitEvent) {
		e.preventDefault();
		titleError = '';
		titleNotice = '';
		busy = true;
		try {
			fillTitle(await api.put<TitleSettings>('/settings/title', titleForm));
			titleNotice = titleForm.template ? 'Modèle enregistré.' : 'Titre automatique désactivé.';
		} catch (e) {
			titleError = errorMessage(e);
		} finally {
			busy = false;
		}
	}

	async function applyTitle() {
		if (!title) return;
		const ok = await ask({
			title: 'Appliquer le modèle aux documents existants ?',
			message: `${title.eligible} ${title.eligible > 1 ? 'documents dont le titre est encore celui du fichier (ou déjà calculé) recevront' : 'document dont le titre est encore celui du fichier (ou déjà calculé) recevra'} un titre d’après le modèle, en tâche de fond. Les titres saisis ou importés ne sont pas touchés. Chaque changement est inscrit au journal.`,
			confirmLabel: 'Appliquer'
		});
		if (!ok) return;
		titleError = '';
		try {
			const r = await api.post<{ queued: number }>('/settings/title/apply', {});
			titleNotice = `${r.queued} ${r.queued > 1 ? 'documents mis' : 'document mis'} en file.`;
		} catch (e) {
			titleError = errorMessage(e);
		}
	}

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
				'Les documents qui remplissent les conditions redeviennent auto-confirmés. Les paliers de l’échantillon et le décompte du garde-fou repartent de zéro : les prochains documents sont tous contrôlés, et les erreurs passées ne comptent plus (elles restent dans les mesures « depuis toujours »). L’action est inscrite au journal.',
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
			<strong>Auto-confirmation suspendue</strong> depuis le {formatDate(data.suspended_at)} :
			{#if stats?.suspended_reason}
				{@const r = stats.suspended_reason}
				{r.errors} erreurs sur {r.checks} contrôles pour le champ « {FIELDS[r.field] ?? r.field} » ({pct(
					r.errors,
					r.checks
				)}, seuil {r.threshold} %).
			{:else}
				trop d’erreurs parmi les derniers contrôles.
			{/if}
			Les documents auto-confirmés attendent une validation humaine ; ceux à contrôler le restent.
		</p>
		<button type="button" onclick={resume}>Reprendre l’auto-confirmation</button>
	</div>
{/if}

{#if stats?.held && !data?.suspended_at}
	<div class="card warning">
		<p>
			<strong>Auto-confirmation en attente</strong> : {stats.checked_since} sur {stats.needed} documents « à contrôler »
			validés depuis la dernière activation. D’ici là, un document qui n’est pas tiré au sort reste non confirmé ; il
			sera réévalué automatiquement une fois ces contrôles validés.
		</p>
		<a href="/documents?status=sample">Documents à contrôler</a>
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
			Les paliers et le décompte du garde-fou repartent de zéro à chaque activation de l’auto-confirmation et à chaque
			reprise. Tant que les premiers contrôles (20, ou moins si le premier palier est plus court) ne sont pas validés,
			aucun document n’est auto-confirmé hors échantillon : les documents retenus sont réévalués ensuite. Le garde-fou porte sur la catégorie, le correspondant et la date, champ par champ, parmi les 100 derniers
			contrôles : au-delà des erreurs tolérées, et à partir de 20 contrôles, l’auto-confirmation est suspendue et les
			administrateurs sont prévenus. Les étiquettes et les champs de la catégorie sont mesurés sans suspendre ; une valeur
			laissée vide puis remplie est comptée à part, et une étiquette technique ou supprimée n’est pas mesurée.
		</p>
		<button disabled={busy}>Enregistrer</button>
	</form>
{/if}

{#if title}
	<form class="card" onsubmit={saveTitle}>
		<h2>Titre automatique</h2>
		{#if titleError}<p class="error">{titleError}</p>{/if}
		{#if titleNotice}<p class="success">{titleNotice}</p>{/if}
		<p class="muted small">
			Une fois les valeurs d’un document arrêtées (auto-confirmation ou validation), son titre est calculé d’après le
			modèle, puis recalculé si la catégorie, le correspondant ou la date sont corrigés. Seul un titre tiré du nom du
			fichier, ou déjà calculé, est remplacé : un titre saisi ou importé reste. Variables :
			<code>{'{correspondant}'}</code>, <code>{'{catégorie}'}</code>, <code>{'{date}'}</code> ; une variable sans
			valeur disparaît avec son séparateur. Modèle vide : fonction désactivée.
		</p>
		<div class="grid2">
			<label
				>Modèle
				<input bind:value={titleForm.template} maxlength="200" placeholder={title.suggested} />
			</label>
			<label
				>Format de la date
				<input bind:value={titleForm.date_format} maxlength="50" placeholder="JJ.MM.AAAA" />
			</label>
		</div>
		<p class="muted small">Date : <code>JJ</code> jour, <code>MM</code> mois, <code>MMMM</code> mois en lettres, <code>AAAA</code> ou <code>AA</code> année.</p>
		<div class="row">
			<button disabled={busy}>Enregistrer le modèle</button>
			{#if !titleForm.template}
				<button type="button" class="secondary" onclick={() => (titleForm.template = title?.suggested ?? '')}
					>Proposer un modèle</button
				>
			{/if}
			{#if title.template}
				<button type="button" class="secondary" disabled={busy || !title.eligible} onclick={applyTitle}
					>Appliquer aux documents existants ({title.eligible})</button
				>
			{/if}
		</div>
	</form>
{/if}

{#if stats}
	<div class="card table-wrap">
		<h2>Mesures</h2>
		<p>
			Palier en cours : {tier}. Contrôles validés : {stats.checks}, dont {stats.errors} avec au moins une correction ({pct(
				stats.errors,
				stats.checks
			)}). Depuis la dernière relance ({formatDate(stats.sampling_since)}), sur les {stats.recent_checks} derniers : {pct(
				stats.recent_errors,
				stats.recent_checks
			)} avec une erreur sur un champ décisif. À contrôler : {stats.pending}
			{stats.pending > 1 ? 'documents' : 'document'}.
		</p>
		{#if stats.recent_by_field.length}
			<h3>Garde-fou (depuis la dernière relance)</h3>
			<table>
				<thead
					><tr
						><th>Champ</th><th class="num">Contrôles</th><th class="num">Erreurs</th><th class="num">Manquantes</th><th
							class="num">Taux</th
						></tr
					></thead
				>
				<tbody>
					{#each stats.recent_by_field as r (r.key + (r.field_id ?? ''))}
						<tr>
							<td
								>{fieldLabel(r)}{#if stats.decisive.includes(r.key)}
									<span class="muted small">(décisif{r.checks < stats.guard_min ? `, ${r.checks} sur ${stats.guard_min} contrôles minimum` : ''})</span
									>{/if}</td
							>
							<td class="num">{r.checks}</td>
							<td class="num">{r.errors}</td>
							<td class="num">{r.missing}</td>
							<td class="num">{pct(r.errors, r.checks)}</td>
						</tr>
					{/each}
				</tbody>
			</table>
		{/if}
		{#if stats.by_field.length}
			<h3>Depuis toujours</h3>
			<table>
				<thead
					><tr
						><th>Champ</th><th class="num">Contrôles</th><th class="num">Erreurs</th><th class="num">Manquantes</th><th
							class="num">Taux</th
						></tr
					></thead
				>
				<tbody>
					{#each stats.by_field as r (r.key + (r.field_id ?? ''))}
						<tr>
							<td>{fieldLabel(r)}</td>
							<td class="num">{r.checks}</td>
							<td class="num">{r.errors}</td>
							<td class="num">{r.missing}</td>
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
