<script lang="ts">
	import { goto } from '$app/navigation';
	import {
		api,
		Dropzone,
		errorMessage,
		formatDay,
		query,
		saved,
		session,
		statusLabels,
		Thumb,
		DeadlinesCard,
		type DocumentPage,
		type FailedJob,
		type JobStats,
		type SemanticProgress,
		type Version
	} from '#lib';

	const version = api.get<Version>('/version');
	let inbox = $state(api.get<DocumentPage>('/documents?status=unconfirmed&limit=1'));
	let review = $state(api.get<DocumentPage>('/documents?status=sample&limit=1'));
	let recent = $state(api.get<DocumentPage>('/documents?sort=added&limit=8'));

	function refresh() {
		inbox = api.get<DocumentPage>('/documents?status=unconfirmed&limit=1');
		recent = api.get<DocumentPage>('/documents?sort=added&limit=8');
		loadJobs();
	}

	// Recherches épinglées (« dossiers virtuels ») avec leur nombre de documents.
	let counts = $state<Record<string, number>>({});
	$effect(() => {
		for (const s of saved.pinned) {
			api
				.get<DocumentPage>(`/documents?${s.query}&limit=1`)
				.then((p) => (counts[s.id] = p.total))
				.catch(() => {});
		}
	});

	let search = $state('');
	function submitSearch(e: SubmitEvent) {
		e.preventDefault();
		const q = search.trim();
		goto(`/documents${query({ q: q || null })}`);
	}
	let canWrite = $derived(session.user?.role !== 'reader');

	// Administrateurs : alerte si les sauvegardes ne fonctionnent pas.
	let backupWarning = $state('');
	$effect(() => {
		if (session.user?.role !== 'admin') return;
		api
			.get<{
				configured: boolean;
				schedule: string | null;
				state: { last_ok_at: string | null; last_error: string | null };
			}>('/backups')
			.then((b) => {
				if (!b.configured) backupWarning = 'Les sauvegardes ne sont pas configurées.';
				else if (b.state.last_error) backupWarning = `La dernière sauvegarde a échoué : ${b.state.last_error}`;
				else if (
					b.schedule &&
					(!b.state.last_ok_at || Date.now() - new Date(b.state.last_ok_at).getTime() > 2 * 86400_000)
				)
					backupWarning = 'Aucune sauvegarde réussie depuis plus de deux jours.';
				else backupWarning = '';
			})
			.catch(() => {});
	});
	// Administrateurs : avancement de la recherche par le sens (reprise du fonds).
	let semantic = $state<SemanticProgress | null>(null);
	$effect(() => {
		if (session.user?.role !== 'admin') return;
		api
			.get<SemanticProgress>('/semantic')
			.then((p) => (semantic = p))
			.catch(() => {});
	});
	let stats = $state<JobStats | null>(null);
	let failed = $state<FailedJob[]>([]);
	let jobError = $state('');

	async function loadJobs() {
		try {
			stats = await api.get<JobStats>('/jobs/stats');
			failed = stats.failed && canWrite ? await api.get<FailedJob[]>('/jobs/failed') : [];
		} catch (e) {
			jobError = errorMessage(e);
		}
	}
	$effect(() => {
		loadJobs();
		const t = setInterval(loadJobs, 10000);
		return () => clearInterval(t);
	});

	async function retry(id: number) {
		try {
			await api.post(`/jobs/${id}/retry`);
			loadJobs();
		} catch (e) {
			jobError = errorMessage(e);
		}
	}
</script>

<svelte:head>
	<title>Gedeon</title>
</svelte:head>

<h1>Bonjour {session.user?.display_name}</h1>

<form class="search" role="search" onsubmit={submitSearch}>
	<input
		type="search"
		placeholder="Rechercher un document…"
		aria-label="Rechercher un document"
		bind:value={search}
	/>
	<button>Rechercher</button>
</form>

{#if backupWarning}
	<p class="card backup-warning">
		{backupWarning} <a href="/parametres">Paramètres › Sauvegardes</a>
	</p>
{/if}

{#if semantic?.enabled && semantic.done < semantic.documents}
	<p class="muted small">
		Recherche par le sens : {semantic.done.toLocaleString('fr-CH')} documents pris en compte sur
		{semantic.documents.toLocaleString('fr-CH')}
		{#if semantic.state === 'error'}<span class="error">(modèle indisponible)</span>{/if}.
		<a href="/parametres">Détails</a>
	</p>
{/if}

{#if canWrite}
	<Dropzone large onuploaded={refresh} />
{/if}

{#if saved.pinned.length}
	<div class="saved-grid">
		{#each saved.pinned as s (s.id)}
			<a class="card stat" href="/documents?{s.query}">
				<strong>{counts[s.id] ?? '…'}</strong>
				<span>{s.name}</span>
			</a>
		{/each}
	</div>
{/if}

<div class="grid2">
	<a class="card stat" href="/documents?status=unconfirmed">
		{#await inbox then p}<strong>{p.total}</strong>{/await}
		<span>{statusLabels.unconfirmed}</span>
	</a>
	<a class="card stat" href="/documents?status=sample">
		{#await review then p}<strong>{p.total}</strong>{/await}
		<span>{statusLabels.sample}</span>
	</a>
</div>

{#if stats && stats.queued + stats.running > 0}
	<p class="muted">
		Traitement en cours : {stats.queued + stats.running} document{stats.queued + stats.running > 1 ? 's' : ''}
		en file (OCR, extraction).
	</p>
{/if}
{#if jobError}<p class="error">{jobError}</p>{/if}
{#if failed.length}
	<div class="card failed">
		<h2>Traitements en échec</h2>
		<table>
			<tbody>
				{#each failed as j (j.id)}
					<tr>
						<td>
							{#if j.document_id}<a href="/documents/{j.document_id}">{j.title ?? 'Document'}</a>{/if}
							<div class="muted small">{j.last_error}</div>
						</td>
						<td><button class="secondary small" onclick={() => retry(j.id)}>Relancer</button></td>
					</tr>
				{/each}
			</tbody>
		</table>
	</div>
{/if}

<DeadlinesCard />

<div class="card">
	<h2>Derniers documents ajoutés</h2>
	{#await recent then p}
		{#if p.items.length === 0}
			<p class="muted">Aucun document. <a href="/documents">Déposer des fichiers</a></p>
		{:else}
			<table>
				<tbody>
					{#each p.items as d (d.id)}
						<tr>
							<td class="thumb-col"><Thumb id={d.id} fileId={d.thumbnail_file_id} small /></td>
							<td><a href="/documents/{d.id}">{d.title}</a></td>
							<td class="muted">{statusLabels[d.status]}</td>
							<td class="nowrap" title="Date du document">{formatDay(d.document_date) || '—'}</td>
						</tr>
					{/each}
				</tbody>
			</table>
		{/if}
	{/await}
</div>

{#await version then v}
	<p class="muted small">Gedeon {v.version}</p>
{/await}

<style>
	.backup-warning {
		border-color: var(--danger);
		color: var(--danger);
	}
	.thumb-col {
		width: 2.5rem;
		padding-right: 0;
	}
	.search {
		display: flex;
		gap: 0.5rem;
		margin-bottom: 1rem;
	}
	.search input {
		flex: 1;
		margin: 0;
		font-size: 1.15rem;
		padding: 0.7rem 0.9rem;
	}
	.search button {
		padding-inline: 1.4rem;
	}
	.saved-grid {
		display: grid;
		grid-template-columns: repeat(auto-fill, minmax(14rem, 1fr));
		gap: 0 1rem;
	}
	.stat {
		display: flex;
		align-items: baseline;
		gap: 0.6rem;
		text-decoration: none;
		color: var(--text);
	}
	.stat strong {
		font-size: 1.8rem;
		color: var(--accent);
	}
	.small {
		font-size: 0.85rem;
	}
	.failed {
		border-color: var(--danger);
	}
	.nowrap {
		white-space: nowrap;
	}
</style>
