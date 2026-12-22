<script lang="ts">
	// Relecture des pages par l'IA (F-63) : qualité de lecture, choix des pages, aperçu de ce qui part,
	// validation du texte relu et retour au texte de Tesseract.
	import {
		api,
		errorMessage,
		formatSize,
		DOUBTFUL_BELOW,
		type AiStatus,
		type RereadPreview,
		type RereadState
	} from './api';

	let {
		documentId,
		canWrite,
		ai,
		version,
		onchanged
	}: {
		documentId: string;
		canWrite: boolean;
		ai: AiStatus | null;
		/** Change quand la fiche est rechargée. */
		version: string;
		onchanged: () => void;
	} = $props();

	let st = $state<RereadState | null>(null);
	let chosen = $state<Record<string, boolean>>({});
	let preview = $state<RereadPreview | null>(null);
	let keep = $state<Record<number, boolean>>({});
	let error = $state('');
	let notice = $state('');
	let busy = $state(false);

	const key = (p: { file_id: string; page: number }) => `${p.file_id}:${p.page}`;
	const pct = (q: number | null) => (q === null ? '—' : `${Math.round(q * 100)} %`);
	const dollars = (m: number) => `${(m / 1e6).toFixed(4)} $`;

	async function load() {
		try {
			const s = await api.get<RereadState>(`/documents/${documentId}/reread`);
			st = s;
			error = '';
			if (s.latest?.status === 'ready') {
				for (const p of s.latest.result ?? [])
					if (keep[p.number] === undefined) keep[p.number] = p.text !== undefined;
			}
		} catch (e) {
			error = errorMessage(e);
		}
	}

	$effect(() => {
		void documentId;
		void version;
		load();
	});
	// Relecture en cours : suivi jusqu'au résultat.
	$effect(() => {
		if (st?.latest?.status !== 'queued') return;
		const t = setTimeout(async () => {
			await load();
			if (st?.latest?.status !== 'queued') onchanged();
		}, 3000);
		return () => clearTimeout(t);
	});

	let doubtful = $derived((st?.pages ?? []).filter((p) => p.quality !== null && p.quality < DOUBTFUL_BELOW));
	let selection = $derived(
		(st?.pages ?? []).filter((p) => chosen[key(p)]).map((p) => ({ file_id: p.file_id, page: p.page }))
	);
	let anyReread = $derived((st?.pages ?? []).some((p) => p.reread));
	let latest = $derived(st?.latest ?? null);
	let missingPages = $derived(
		latest?.status === 'ready' ? (latest.result ?? []).filter((p) => p.text === undefined).map((p) => p.number) : []
	);

	function chooseDoubtful() {
		chosen = {};
		for (const p of doubtful.slice(0, st?.max_pages ?? 20)) if (p.renderable) chosen[key(p)] = true;
	}

	async function run<T>(f: () => Promise<T>, ok?: string) {
		error = '';
		notice = '';
		busy = true;
		try {
			await f();
			if (ok) notice = ok;
		} catch (e) {
			error = errorMessage(e);
		} finally {
			busy = false;
		}
	}

	const askPreview = () =>
		run(async () => {
			preview = await api.post<RereadPreview>(`/documents/${documentId}/reread/preview`, { pages: selection });
		});
	const send = () =>
		run(async () => {
			await api.post(`/documents/${documentId}/reread`, { pages: selection });
			preview = null;
			chosen = {};
			keep = {};
			await load();
			onchanged();
		}, 'Relecture demandée : le texte relu s’affichera ici pour validation.');
	const applyText = (rid: string) =>
		run(async () => {
			const pages = (latest?.result ?? []).filter((p) => keep[p.number]).map((p) => p.number);
			await api.post(`/documents/${documentId}/reread/${rid}/apply`, { pages });
			await load();
			onchanged();
		}, 'Texte relu appliqué : la recherche et la classification l’utilisent désormais.');
	const discard = (rid: string) =>
		run(async () => {
			await api.post(`/documents/${documentId}/reread/${rid}/discard`, {});
			await load();
		});
	const revert = () =>
		run(async () => {
			await api.post(`/documents/${documentId}/reread/revert`, {});
			await load();
			onchanged();
		}, 'Texte de Tesseract rétabli.');
</script>

{#if st && (doubtful.length || anyReread || latest || (canWrite && ai?.reread))}
	<div class="card">
		<h2>
			Lecture du texte
			{#if doubtful.length}<span class="badge warn-badge">lecture douteuse</span>{/if}
		</h2>
		{#if error}<p class="error">{error}</p>{/if}
		{#if notice}<p class="success">{notice}</p>{/if}
		{#if doubtful.length}
			<p class="muted small">
				{doubtful.length === 1 ? 'Une page semble mal lue' : `${doubtful.length} pages semblent mal lues`} (estimation
				sans IA : part de mots plausibles).
			</p>
		{/if}

		{#if latest?.status === 'queued'}
			<p class="info">Relecture par l’IA en cours…</p>
		{:else if latest?.status === 'failed'}
			<p class="error">Relecture sans résultat : {latest.error}</p>
			{#if canWrite}<button class="secondary small" disabled={busy} onclick={() => discard(latest!.id)}>Fermer</button>{/if}
		{:else if latest?.status === 'ready'}
			<h3>Texte relu, à valider</h3>
			<p class="muted small">
				Comparez avec le texte lu par Tesseract ; seules les pages cochées remplaceront ce texte (recherche,
				classification). Le PDF n’est pas modifié. Coût : {dollars(latest.cost_micros)}.
			</p>
			{#if missingPages.length > 0}
				<p class="warning" role="alert">
					Absente(s) de la réponse de l’IA : page(s) {missingPages.join(', ')}. Non relue(s), le texte de
					Tesseract y est conservé ; relancez une relecture si besoin.
				</p>
			{/if}
			{#each latest.result ?? [] as p (p.number)}
				<div class="compare">
					{#if p.text === undefined}
						<span class="muted">Page {p.number} : absente de la réponse, non relue</span>
					{:else}
						<label class="inline"
							><input type="checkbox" bind:checked={keep[p.number]} disabled={!canWrite} /> Page {p.number}</label
						>
					{/if}
					<div class="cols">
						<div>
							<span class="muted small">Tesseract</span>
							<pre>{p.previous || '(aucun texte)'}</pre>
						</div>
						<div>
							<span class="muted small">Relu par l’IA</span>
							<pre>{p.text ?? '(absente de la réponse)'}</pre>
						</div>
					</div>
				</div>
			{/each}
			{#if canWrite}
				<div class="row">
					<button disabled={busy || !Object.values(keep).some(Boolean)} onclick={() => applyText(latest!.id)}
						>Appliquer le texte relu</button
					>
					<button class="secondary" disabled={busy} onclick={() => discard(latest!.id)}>Écarter</button>
				</div>
			{/if}
		{/if}

		{#if canWrite && ai?.reread && latest?.status !== 'queued' && latest?.status !== 'ready'}
			<details open={doubtful.length > 0}>
				<summary>Faire relire par l’IA…</summary>
				<p class="muted small">
					Choisissez les pages ({st.max_pages} au plus). Rien ne part sans votre confirmation.
					{#if doubtful.length}<button type="button" class="link" onclick={chooseDoubtful}
							>Choisir les pages douteuses</button
						>{/if}
				</p>
				<ul class="pages">
					{#each st.pages as p (key(p))}
						<li>
							<label class="inline" title={p.renderable ? '' : 'Pas d’image pour ce fichier'}
								><input
									type="checkbox"
									bind:checked={chosen[key(p)]}
									disabled={!p.renderable}
									onchange={() => (preview = null)}
								/>
								Page {p.number}
								<span class:low={p.quality !== null && p.quality < DOUBTFUL_BELOW} class="muted small"
									>{pct(p.quality)}</span
								>
								{#if p.reread}<span class="badge">relue</span>{/if}</label
							>
						</li>
					{/each}
				</ul>
				{#if preview}
					<div class="card warn">
						<p>
							<strong>Les images de {preview.pages.length} page(s) vont quitter votre instance</strong> pour être lues
							par {preview.provider} ({preview.model}) : {formatSize(preview.bytes)} au total, sans les métadonnées du
							fichier. Le texte lu du document et votre catalogue de classement partent aussi.
						</p>
						<p class="small">
							Coût probable : {dollars(preview.estimated_cost_micros)} ; au plus {dollars(preview.max_cost_micros)}
							(réservé sur le plafond mensuel).
						</p>
						{#if preview.notes.length}
							<ul class="small">
								{#each preview.notes as n (n.number)}
									<li>
										Page {n.number} : {n.notes.join(', ')}{#if n.notes.length && n.warnings.length}&nbsp;; {/if}
										{#if n.warnings.length}<strong class="low">{n.warnings.join(' ; ')}</strong>{/if}
									</li>
								{/each}
							</ul>
						{/if}
						<div class="row">
							<button disabled={busy} onclick={send}>Envoyer pour relecture</button>
							<button class="secondary" onclick={() => (preview = null)}>Annuler</button>
						</div>
					</div>
				{:else}
					<button
						class="secondary small"
						disabled={busy || selection.length === 0 || selection.length > st.max_pages}
						onclick={askPreview}>Faire relire {selection.length || ''} page(s) par l’IA</button
					>
				{/if}
			</details>
		{/if}

		{#if canWrite && anyReread && latest?.status !== 'ready'}
			<p class="small">
				Pages relues : {st.pages
					.filter((p) => p.reread)
					.map((p) => p.number)
					.join(', ')}.
				<button type="button" class="link" disabled={busy} onclick={revert}>Revenir au texte de Tesseract</button>
			</p>
		{/if}
	</div>
{/if}

<style>
	.warning {
		border-left: 4px solid var(--warning, #c80);
		padding-left: 0.5rem;
	}
	.small {
		font-size: 0.85rem;
	}
	.inline {
		display: inline-flex;
		align-items: center;
		gap: 0.4rem;
		font-weight: normal;
	}
	.pages {
		list-style: none;
		padding: 0;
		display: flex;
		flex-wrap: wrap;
		gap: 0.25rem 1rem;
	}
	.low {
		color: var(--danger, #b00);
	}
	.cols {
		display: grid;
		grid-template-columns: 1fr 1fr;
		gap: 0.5rem;
	}
	.cols pre {
		white-space: pre-wrap;
		max-height: 18rem;
		overflow: auto;
		font-size: 0.8rem;
	}
	.warn-badge {
		background: var(--warning, #c80);
		color: #fff;
	}
	.link {
		background: none;
		border: none;
		padding: 0;
		color: var(--link, inherit);
		text-decoration: underline;
		cursor: pointer;
	}
</style>
