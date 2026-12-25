<script lang="ts">
	import { api, errorMessage, formatDate, m, type AuditEntry } from '#lib';

	const PAGE = 100;

	const labels: Record<string, string> = {
		'auth.login': m.audit_login(),
		'auth.login_failed': m.audit_login_failed(),
		'auth.logout': m.audit_logout(),
		'auth.password_changed': m.audit_password_changed(),
		'auth.session_closed': m.audit_session_closed(),
		'auth.totp_enabled': m.audit_totp_enabled(),
		'auth.totp_disabled': m.audit_totp_disabled(),
		'user.created': m.audit_user_created(),
		'user.updated': m.audit_user_updated(),
		'user.password_reset': m.audit_password_reset(),
		'user.unlocked': m.audit_user_unlocked(),
		'user.totp_reset': m.audit_totp_reset()
	};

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
					<td>{labels[e.action] ?? e.action}</td>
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
