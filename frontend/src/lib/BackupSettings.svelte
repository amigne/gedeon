<script lang="ts">
	// Sauvegardes : état, archives présentes, sauvegarde immédiate (administrateurs).
	import { api, errorMessage, formatDate, formatSize } from './api';

	interface Overview {
		configured: boolean;
		recipients: number;
		schedule: string | null;
		dir: string;
		keep_daily: number;
		keep_weekly: number;
		keep_monthly: number;
		state: {
			run_requested: boolean;
			last_run_at: string | null;
			last_ok_at: string | null;
			last_error: string | null;
			last_archive: string | null;
			last_size: number | null;
		};
		archives: { name: string; size: number; created_at: string }[];
		archives_unavailable: boolean;
	}

	let data = $state<Overview | null>(null);
	let error = $state('');
	let notice = $state('');

	async function load() {
		try {
			data = await api.get<Overview>('/backups');
		} catch (e) {
			error = errorMessage(e);
		}
	}
	$effect(() => {
		load();
		const t = setInterval(load, 10000);
		return () => clearInterval(t);
	});

	async function run() {
		error = '';
		try {
			await api.post('/backups/run', {});
			notice = 'Sauvegarde demandée : elle démarre dans moins d’une minute.';
			load();
		} catch (e) {
			error = errorMessage(e);
		}
	}

	// En échec si la dernière tentative a échoué ; en retard si rien depuis plus de 2 jours.
	let failed = $derived(!!data?.state.last_error);
	let stale = $derived(
		!!data?.schedule &&
			(!data.state.last_ok_at || Date.now() - new Date(data.state.last_ok_at).getTime() > 2 * 86400_000)
	);
</script>

{#if error}<p class="error">{error}</p>{/if}
{#if notice}<p class="success">{notice}</p>{/if}

{#if data}
	<div class="card">
		<h2>Sauvegardes</h2>
		{#if !data.configured}
			<p class="warn-text">
				Aucune sauvegarde : aucune clé publique age n’est configurée (<code>backup.recipients</code>).
			</p>
		{:else}
			<p>
				{#if data.schedule}Chaque jour à {data.schedule}{:else}Pas de sauvegarde planifiée (<code>backup.time</code>){/if}
				· chiffrées pour {data.recipients} clé{data.recipients > 1 ? 's' : ''} age
				· conservées : {data.keep_daily} quotidiennes, {data.keep_weekly} hebdomadaires, {data.keep_monthly} mensuelles
			</p>
			<p class="muted small">Dossier : <code>{data.dir}</code> (à exporter hors du serveur, par exemple avec rclone).</p>
		{/if}

		<dl class="state">
			<dt>Dernière réussite</dt>
			<dd>
				{#if data.state.last_ok_at}
					{formatDate(data.state.last_ok_at)}
					{#if data.state.last_archive}· {data.state.last_archive}{/if}
					{#if data.state.last_size != null}· {formatSize(data.state.last_size)}{/if}
				{:else}jamais{/if}
			</dd>
			{#if failed}
				<dt>Dernier échec</dt>
				<dd class="error">
					{data.state.last_run_at ? formatDate(data.state.last_run_at) : ''} : {data.state.last_error}
				</dd>
			{/if}
		</dl>
		{#if stale && !failed}<p class="warn-text">Aucune sauvegarde réussie depuis plus de deux jours.</p>{/if}

		<div class="row">
			<button disabled={!data.configured || data.state.run_requested} onclick={run}>
				{data.state.run_requested ? 'Sauvegarde en attente…' : 'Sauvegarder maintenant'}
			</button>
		</div>
	</div>

	<div class="card">
		<h2>Archives présentes</h2>
		{#if data.archives_unavailable}
			<p class="muted">Le dossier des sauvegardes n’est pas lisible par le serveur web.</p>
		{:else if data.archives.length === 0}
			<p class="muted">Aucune archive.</p>
		{:else}
			<table>
				<tbody>
					{#each data.archives as a (a.name)}
						<tr>
							<td>{formatDate(a.created_at)}</td>
							<td><code>{a.name}</code></td>
							<td class="nowrap">{formatSize(a.size)}</td>
						</tr>
					{/each}
				</tbody>
			</table>
		{/if}
		<p class="muted small">
			Restauration : <code>gedeon restore --identity &lt;clé privée&gt; &lt;archive&gt;</code> dans une installation neuve
			(voir docs/sauvegarde.md). La clé privée ne doit jamais être sur ce serveur.
		</p>
	</div>
{/if}

<style>
	.state {
		display: grid;
		grid-template-columns: max-content 1fr;
		gap: 0.3rem 1rem;
		margin: 0.75rem 0;
	}
	.state dt {
		color: var(--muted);
	}
	.state dd {
		margin: 0;
	}
	.small {
		font-size: 0.85rem;
	}
	.warn-text {
		color: var(--danger);
	}
</style>
