<script lang="ts">
	import { api, formatDate, type AuditEntry } from '#lib';

	const PAGE = 100;

	const labels: Record<string, string> = {
		'auth.login': 'Connexion',
		'auth.login_failed': 'Échec de connexion',
		'auth.logout': 'Déconnexion',
		'auth.password_changed': 'Mot de passe modifié',
		'auth.session_closed': 'Session fermée',
		'auth.totp_enabled': '2FA activée',
		'auth.totp_disabled': '2FA désactivée',
		'user.created': 'Compte créé',
		'user.updated': 'Compte modifié',
		'user.password_reset': 'Mot de passe redéfini',
		'user.unlocked': 'Compte déverrouillé',
		'user.totp_reset': '2FA retirée'
	};

	let entries = $state<AuditEntry[]>([]);
	let more = $state(true);
	let loading = $state(false);

	async function loadMore() {
		loading = true;
		const before = entries.at(-1)?.id;
		const page = await api.get<AuditEntry[]>(
			`/audit?limit=${PAGE}${before ? `&before=${before}` : ''}`
		);
		entries = [...entries, ...page];
		more = page.length === PAGE;
		loading = false;
	}

	loadMore();
</script>

<svelte:head>
	<title>Journal — Gedeon</title>
</svelte:head>

<h1>Journal d'activité</h1>

<div class="card table-wrap">
	<table>
		<thead><tr><th>Date</th><th>Compte</th><th>Action</th><th>Cible</th><th>Adresse</th></tr></thead>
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
	{#if more}
		<button class="secondary" onclick={loadMore} disabled={loading}>Plus ancien</button>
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
