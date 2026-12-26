<script lang="ts">
	import { api, auditLabels, errorMessage, formatDate, m, type AuditEntry } from '#lib';

	const PAGE = 100;

	let entries = $state<AuditEntry[]>([]);
	let more = $state(true);
	let loading = $state(false);
	let error = $state('');

	async function loadMore() {
		loading = true;
		error = '';
		const before = entries.at(-1)?.id;
		try {
			const page = await api.get<AuditEntry[]>(
				`/audit?limit=${PAGE}${before ? `&before=${before}` : ''}`
			);
			entries = [...entries, ...page];
			more = page.length === PAGE;
		} catch (e) {
			error = errorMessage(e);
		} finally {
			loading = false;
		}
	}

	loadMore();
</script>

<svelte:head>
	<title>{m.common_page_title({ page: m.nav_audit() })}</title>
</svelte:head>

<h1>{m.audit_title()}</h1>

<div class="card table-wrap">
	<table>
		<thead><tr><th>{m.common_date()}</th><th>{m.audit_account()}</th><th>{m.audit_action()}</th><th>{m.audit_target()}</th><th>{m.account_address()}</th></tr></thead>
		<tbody>
			{#each entries as e (e.id)}
				<tr class:failed={e.action === 'auth.login_failed'}>
					<td>{formatDate(e.at)}</td>
					<td>{e.username ?? '—'}</td>
					<td>{auditLabels[e.action] ?? e.action}</td>
					<td>{e.target ?? ''}</td>
					<td>{e.ip ?? ''}</td>
				</tr>
			{/each}
		</tbody>
	</table>
	{#if error}<p class="error" role="alert">{error}</p>{/if}
	{#if more}
		<button class="secondary" onclick={loadMore} disabled={loading}
			>{error ? m.common_retry() : m.audit_older()}</button
		>
	{/if}
</div>

<style>
	tr.failed td:nth-child(3) {
		color: var(--danger);
	}

	button {
		margin-top: 1rem;
	}
</style>
