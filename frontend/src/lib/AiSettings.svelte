<script lang="ts">
	// Classification par l'IA (F-60) : fournisseur, clé, plafonds, test et consommation (administrateurs).
	import { api, errorMessage, formatDate } from './api';
	import { ask } from './dialog.svelte';
	import BackfillPanel from './BackfillPanel.svelte';

	type Provider = 'anthropic' | 'mistral' | 'openai' | 'openai_compatible';
	interface Model {
		id: string;
		label: string;
		input: number;
		output: number;
	}
	interface Settings {
		enabled: boolean;
		provider: Provider;
		model: string;
		has_key: boolean;
		monthly_budget_cents: number;
		max_chars: number;
		instructions: string;
		updated_at: string | null;
		reread_enabled: boolean;
		backfill_enabled: boolean;
		providers: { id: Provider; label: string; available: boolean }[];
		models: Model[];
		effort: string;
		max_tokens: number;
	}
	interface MonthUsage {
		month: string;
		calls: number;
		failures: number;
		input_tokens: number;
		output_tokens: number;
		cache_write_tokens: number;
		cache_read_tokens: number;
		cost_micros: number;
		capped_at: string | null;
		reset_micros: number;
		reset_at: string | null;
	}
	interface Usage {
		month: string;
		budget_micros: number;
		spent_micros: number;
		capped: boolean;
		months: MonthUsage[];
	}

	let data = $state<Settings | null>(null);
	let usage = $state<Usage | null>(null);
	let form = $state({
		enabled: false,
		provider: 'anthropic' as Provider,
		model: '',
		api_key: '',
		clear_key: false,
		budget: '5.00',
		max_chars: 12000,
		instructions: '',
		reread_enabled: false,
		backfill_enabled: false
	});
	let error = $state('');
	let notice = $state('');
	let busy = $state(false);

	function fill(s: Settings) {
		data = s;
		form = {
			enabled: s.enabled,
			provider: s.provider,
			model: s.model,
			api_key: '',
			clear_key: false,
			budget: (s.monthly_budget_cents / 100).toFixed(2),
			max_chars: s.max_chars,
			instructions: s.instructions,
			reread_enabled: s.reread_enabled,
			backfill_enabled: s.backfill_enabled
		};
	}

	async function loadUsage() {
		try {
			usage = await api.get<Usage>('/settings/ai/usage');
		} catch (e) {
			error = errorMessage(e);
		}
	}

	$effect(() => {
		api
			.get<Settings>('/settings/ai')
			.then(fill)
			.catch((e) => (error = errorMessage(e)));
		loadUsage();
	});

	const dollars = (micros: number) => `${(micros / 1e6).toFixed(micros > 0 && micros < 10000 ? 4 : 2)} $`;
	const n = (v: number) => v.toLocaleString('fr-CH');
	const monthLabel = (m: string) => {
		const [y, mo] = m.split('-').map(Number);
		return new Date(y, mo - 1, 1).toLocaleDateString('fr-CH', { month: 'long', year: 'numeric' });
	};
	let model = $derived(data?.models.find((m) => m.id === form.model));
	// Ordre de grandeur pour un document de la taille maximale (environ 3,5 caractères par token).
	let perDoc = $derived(
		model ? ((form.max_chars / 3.5 + 3000) * model.input + 600 * model.output) / 1e6 : 0
	);

	async function save(e: SubmitEvent) {
		e.preventDefault();
		error = '';
		notice = '';
		const cents = Math.round(Number(form.budget.replace(',', '.')) * 100);
		if (!Number.isFinite(cents) || cents < 0) {
			error = 'Plafond mensuel invalide.';
			return;
		}
		busy = true;
		try {
			const body: Record<string, unknown> = {
				enabled: form.enabled,
				provider: form.provider,
				model: form.model,
				monthly_budget_cents: cents,
				max_chars: Number(form.max_chars),
				instructions: form.instructions,
				reread_enabled: form.reread_enabled,
				backfill_enabled: form.backfill_enabled
			};
			if (form.api_key.trim()) body.api_key = form.api_key.trim();
			if (form.clear_key) body.clear_key = true;
			fill(await api.put<Settings>('/settings/ai', body));
			notice = 'Réglages enregistrés.';
			loadUsage();
		} catch (e) {
			error = errorMessage(e);
		} finally {
			busy = false;
		}
	}

	/** Remise à zéro du compteur du mois : la dépense réelle reste dans l'historique. */
	async function resetMonth() {
		const ok = await ask({
			title: 'Remettre à zéro le compteur du mois ?',
			message:
				'Le plafond repart de zéro pour ce mois-ci : de nouveaux appels sont possibles et les documents en attente de l’IA sont repris, dans l’ordre d’arrivée. La dépense réelle reste dans l’historique ; l’action est inscrite au journal.',
			confirmLabel: 'Remettre à zéro'
		});
		if (!ok) return;
		error = '';
		notice = '';
		try {
			usage = await api.post<Usage>('/settings/ai/usage/reset', {});
			notice = 'Compteur du mois remis à zéro.';
		} catch (e) {
			error = errorMessage(e);
		}
	}

	async function test() {
		error = '';
		notice = '';
		busy = true;
		try {
			await api.post('/settings/ai/test', {});
			notice = 'Connexion réussie : la clé et le modèle sont acceptés.';
		} catch (e) {
			error = errorMessage(e);
		} finally {
			busy = false;
		}
	}
</script>

<p class="muted">
	Après la lecture de chaque nouveau document (OCR), l’IA propose sa catégorie, son correspondant, sa date, ses
	champs, ses étiquettes et d’éventuels points de découpage, avec un niveau de confiance pour chacun. Ses propositions
	sont des valeurs candidates, comme celles de Gedeon et des sources d’arrivée ; la valeur retenue s’applique au
	document, mais seul un humain le confirme. L’état du document est calculé après sa réponse.
</p>
{#if error}<p class="error">{error}</p>{/if}
{#if notice}<p class="success">{notice}</p>{/if}

{#if usage?.capped}
	<p class="card warning">
		<strong>Plafond mensuel atteint.</strong> Plus aucune proposition jusqu’au 1er du mois prochain, sauf si vous relevez
		le plafond ci-dessous ou remettez le compteur du mois à zéro. Les nouveaux documents restent « en attente de l’IA »
		et seront repris dans l’ordre d’arrivée.
	</p>
{/if}

{#if data}
	<form class="card" onsubmit={save}>
		<h2>Fournisseur</h2>
		<label class="inline"
			><input type="checkbox" bind:checked={form.enabled} /> Proposer un classement par l’IA pour les nouveaux documents</label
		>
		<div class="grid2">
			<label
				>Fournisseur
				<select bind:value={form.provider}>
					{#each data.providers as p (p.id)}
						<option value={p.id} disabled={!p.available}>{p.label}{p.available ? '' : ' (bientôt)'}</option>
					{/each}
				</select>
			</label>
			<label
				>Modèle
				<select bind:value={form.model}>
					{#each data.models as m (m.id)}
						<option value={m.id}>{m.label} : {m.input} $ / {m.output} $ par million de tokens</option>
					{/each}
				</select>
			</label>
		</div>
		<label
			>Clé d’API {data.has_key ? '(laisser vide pour la conserver)' : ''}
			<input
				type="password"
				bind:value={form.api_key}
				maxlength="500"
				autocomplete="off"
				disabled={form.clear_key}
				placeholder={data.has_key ? '••••••••' : 'sk-ant-…'}
			/>
		</label>
		{#if data.has_key}
			<label class="inline"><input type="checkbox" bind:checked={form.clear_key} /> Effacer la clé enregistrée</label>
		{/if}
		<div class="grid2">
			<label
				>Plafond de dépense mensuel (dollars)
				<input bind:value={form.budget} inputmode="decimal" required />
			</label>
			<label
				>Texte envoyé au plus par document (caractères)
				<input type="number" min="1000" max="100000" step="1000" bind:value={form.max_chars} required />
			</label>
		</div>
		<p class="muted small">
			Coût estimé : environ {perDoc.toFixed(4)} $ par document de cette taille ; le plafond n’est jamais dépassé (le
			coût maximal d’un appel est réservé avant l’envoi). Une fois atteint, plus aucun appel jusqu’au mois suivant ; un
			e-mail prévient les administrateurs. Mettre 0 suspend tous les appels.
		</p>
		<label
			>Consignes supplémentaires (facultatif)
			<textarea
				bind:value={form.instructions}
				maxlength="500"
				rows="3"
				placeholder="Ex. : les décomptes de caisse maladie vont dans « Santé »."
			></textarea>
		</label>
		<h2>Autres usages</h2>
		<label class="inline"
			><input type="checkbox" bind:checked={form.reread_enabled} /> Relecture des pages par l’IA (sur demande, document par
			document)</label
		>
		<p class="muted small">
			Sur la fiche d’un document mal lu, un éditeur peut faire relire les pages qu’il choisit. <strong
				>Exception : l’image de ces pages est envoyée au fournisseur</strong
			> (1568 pixels au plus, sans les métadonnées du fichier), jamais automatiquement.
		</p>
		<label class="inline"
			><input type="checkbox" bind:checked={form.backfill_enabled} /> Reproposer par lots les documents non confirmés (moitié
			prix)</label
		>
		<p class="muted small">
			Propose un classement pour les documents non confirmés (fonds migré compris), en lots traités par le fournisseur en
			quelques heures. Seul le texte part, comme pour les nouveaux documents. Lancement ci-dessous, une fois activée.
		</p>
		<p class="muted small">
			Ce qui est envoyé pour une proposition : le texte lu du document (tronqué), son titre et la liste de vos catégories,
			champs, correspondants et étiquettes. Jamais le fichier. La clé est chiffrée et n’est jamais réaffichée. Réglages
			techniques : effort « {data.effort} », {n(data.max_tokens)} tokens de réponse au plus.
			{#if data.updated_at}Dernière modification : {formatDate(data.updated_at)}.{/if}
		</p>
		<div class="row">
			<button disabled={busy}>Enregistrer</button>
			<button type="button" class="secondary" disabled={busy || !data.has_key} onclick={test}
				>Tester la connexion</button
			>
		</div>
	</form>

	{#if data.backfill_enabled && data.has_key}
		<BackfillPanel onchange={loadUsage} />
	{/if}

	<div class="card table-wrap">
		<h2>Consommation</h2>
		{#if usage}
			<p>
				Ce mois-ci : {dollars(usage.spent_micros)} sur {dollars(usage.budget_micros)}
				<progress max={usage.budget_micros || 1} value={Math.min(usage.spent_micros, usage.budget_micros)}></progress>
				<button type="button" class="secondary small" onclick={resetMonth}>Remettre à zéro le compteur du mois</button>
			</p>
			{#if usage.months[0]?.month === usage.month && usage.months[0].reset_at}
				<p class="muted small">
					Compteur remis à zéro le {formatDate(usage.months[0].reset_at)} ({dollars(usage.months[0].reset_micros)} déjà
					dépensés ce mois-là, comptés dans l’historique).
				</p>
			{/if}
			{#if usage.months.length}
				<table>
					<thead>
						<tr>
							<th>Mois</th>
							<th class="num">Appels</th>
							<th class="num">Échecs</th>
							<th class="num">Tokens d’entrée</th>
							<th class="num">dont cache (écrit / lu)</th>
							<th class="num">Tokens de sortie</th>
							<th class="num">Coût estimé</th>
						</tr>
					</thead>
					<tbody>
						{#each usage.months as m (m.month)}
							<tr>
								<td>{monthLabel(m.month)}{m.capped_at ? ' (plafond atteint)' : ''}</td>
								<td class="num">{n(m.calls)}</td>
								<td class="num">{n(m.failures)}</td>
								<td class="num">{n(m.input_tokens + m.cache_write_tokens + m.cache_read_tokens)}</td>
								<td class="num">{n(m.cache_write_tokens)} / {n(m.cache_read_tokens)}</td>
								<td class="num">{n(m.output_tokens)}</td>
								<td class="num">{dollars(m.cost_micros)}</td>
							</tr>
						{/each}
					</tbody>
				</table>
				<p class="muted small">
					Coût calculé d’après les tarifs publics du fournisseur ; la facture du fournisseur fait foi.
				</p>
			{:else}
				<p class="muted">Aucun appel pour l’instant.</p>
			{/if}
		{/if}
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
	textarea {
		width: 100%;
	}
</style>
