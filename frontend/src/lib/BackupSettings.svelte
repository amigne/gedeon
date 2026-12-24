<script lang="ts">
	// Sauvegardes : état, archives présentes, sauvegarde immédiate (administrateurs).
	import { api, errorMessage } from './api';
	import { formatDate, formatSize, m } from './i18n';
	import Rich from './Rich.svelte';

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
		archives: {
			name: string;
			size: number;
			created_at: string;
			incomplete: boolean;
			missing_files: number | null;
		}[];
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
			notice = m.backup_requested();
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
		<h2>{m.backup_title()}</h2>
		{#if !data.configured}
			<p class="warn-text">
				<Rich text={m.backup_no_key()} />
			</p>
		{:else}
			<p>
				{#if data.schedule}{m.backup_daily_at({ time: data.schedule })}{:else}<Rich text={m.backup_not_scheduled()} />{/if}
				· {m.backup_encrypted({ n: data.recipients })}
				· {m.backup_kept({ daily: data.keep_daily, weekly: data.keep_weekly, monthly: data.keep_monthly })}
			</p>
			<p class="muted small">{m.backup_folder()} <code>{data.dir}</code> {m.backup_folder_note()}</p>
		{/if}

		<dl class="state">
			<dt>{m.backup_last_ok()}</dt>
			<dd>
				{#if data.state.last_ok_at}
					{formatDate(data.state.last_ok_at)}
					{#if data.state.last_archive}· {data.state.last_archive}{/if}
					{#if data.state.last_size != null}· {formatSize(data.state.last_size)}{/if}
				{:else}{m.backup_never()}{/if}
			</dd>
			{#if failed}
				<dt>{m.backup_last_failure()}</dt>
				<dd class="error">
					{m.backup_failure({
						date: data.state.last_run_at ? formatDate(data.state.last_run_at) : '',
						error: data.state.last_error ?? ''
					})}
				</dd>
			{/if}
		</dl>
		{#if stale && !failed}<p class="warn-text">{m.backup_stale()}</p>{/if}

		<div class="row">
			<button disabled={!data.configured || data.state.run_requested} onclick={run}>
				{data.state.run_requested ? m.backup_pending() : m.backup_now()}
			</button>
		</div>
	</div>

	<div class="card">
		<h2>{m.backup_archives()}</h2>
		{#if data.archives_unavailable}
			<p class="muted">{m.backup_unreadable()}</p>
		{:else if data.archives.length === 0}
			<p class="muted">{m.backup_no_archive()}</p>
		{:else}
			<table>
				<tbody>
					{#each data.archives as a (a.name)}
						<tr>
							<td>{formatDate(a.created_at)}</td>
							<td>
								<code>{a.name}</code>
								{#if a.incomplete}
									<span class="warn-text small">
										{a.missing_files == null
											? m.backup_incomplete()
											: m.backup_incomplete_n({ n: a.missing_files })}
									</span>
								{/if}
							</td>
							<td class="nowrap">{formatSize(a.size)}</td>
						</tr>
					{/each}
				</tbody>
			</table>
		{/if}
		<p class="muted small">
			<Rich text={m.backup_restore()} />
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
