<script lang="ts">
	import { ApiError, api, ask, askText, roleLabels, session, type Role, type User } from '#lib';

	let users = $state<User[]>([]);
	let error = $state('');
	let notice = $state('');

	function fail(e: unknown) {
		notice = '';
		error = e instanceof ApiError ? e.message : 'Une erreur est survenue.';
	}

	async function load() {
		try {
			users = await api.get<User[]>('/users');
		} catch (e) {
			fail(e);
		}
	}

	// --- Création ---
	let creating = $state(false);
	let form = $state({ username: '', display_name: '', email: '', role: 'reader' as Role, password: '' });

	async function create(event: SubmitEvent) {
		event.preventDefault();
		error = '';
		try {
			await api.post('/users', { ...form, email: form.email || null });
			notice = `Compte « ${form.username} » créé.`;
			form = { username: '', display_name: '', email: '', role: 'reader', password: '' };
			creating = false;
			load();
		} catch (e) {
			fail(e);
		}
	}

	async function act(promise: Promise<unknown>, text: string) {
		error = '';
		try {
			await promise;
			notice = text;
			load();
		} catch (e) {
			fail(e);
		}
	}

	function setRole(u: User, role: Role) {
		act(api.patch(`/users/${u.id}`, { role }), `Rôle de ${u.display_name} modifié.`);
	}

	function toggleDisabled(u: User) {
		act(
			api.patch(`/users/${u.id}`, { disabled: !u.disabled }),
			`Compte ${u.display_name} ${u.disabled ? 'réactivé' : 'désactivé'}.`
		);
	}

	async function resetPassword(u: User) {
		const pwd = await askText({
			title: `Nouveau mot de passe pour ${u.display_name}`,
			message: 'Ses sessions seront fermées. Communiquez-lui ce mot de passe par un canal sûr.',
			input: {
				label: 'Mot de passe (12 caractères minimum)',
				type: 'password',
				minlength: 12,
				maxlength: 256,
				autocomplete: 'new-password'
			},
			confirmLabel: 'Redéfinir'
		});
		if (pwd) act(api.post(`/users/${u.id}/password`, { new_password: pwd }), 'Mot de passe redéfini.');
	}

	async function resetTotp(u: User) {
		const ok = await ask({
			title: 'Désactiver la double authentification ?',
			message: `${u.display_name} pourra se connecter avec son seul mot de passe jusqu’à sa réactivation.`,
			confirmLabel: 'Désactiver',
			danger: true
		});
		if (ok) act(api.delete(`/users/${u.id}/totp`), 'Double authentification désactivée.');
	}

	load();
</script>

<svelte:head>
	<title>Utilisateurs — Gedeon</title>
</svelte:head>

<div class="row head">
	<h1>Utilisateurs</h1>
	<button onclick={() => (creating = !creating)}>{creating ? 'Annuler' : 'Nouveau compte'}</button>
</div>

{#if error}<p class="error" role="alert">{error}</p>{/if}
{#if notice}<p class="success">{notice}</p>{/if}

{#if creating}
	<form class="card grid" onsubmit={create}>
		<label>Identifiant <input bind:value={form.username} required autocapitalize="none" /></label>
		<label>Nom affiché <input bind:value={form.display_name} required /></label>
		<label>E-mail <span class="muted">(facultatif)</span><input type="email" bind:value={form.email} /></label>
		<label
			>Rôle
			<select bind:value={form.role}>
				{#each Object.entries(roleLabels) as [value, label] (value)}
					<option {value}>{label}</option>
				{/each}
			</select>
		</label>
		<label
			>Mot de passe initial
			<input type="password" bind:value={form.password} minlength="12" autocomplete="new-password" required />
		</label>
		<div><button type="submit">Créer</button></div>
	</form>
{/if}

<div class="card table-wrap">
	<table>
		<thead>
			<tr><th>Compte</th><th>Rôle</th><th>État</th><th>Actions</th></tr>
		</thead>
		<tbody>
			{#each users as u (u.id)}
				<tr class:disabled={u.disabled}>
					<td>
						<strong>{u.display_name}</strong><br />
						<span class="muted">{u.username}{u.email ? ` · ${u.email}` : ''}</span>
					</td>
					<td>
						<select
							value={u.role}
							onchange={(e) => setRole(u, (e.currentTarget as HTMLSelectElement).value as Role)}
							aria-label="Rôle"
						>
							{#each Object.entries(roleLabels) as [value, label] (value)}
								<option {value}>{label}</option>
							{/each}
						</select>
					</td>
					<td>
						{#if u.disabled}<span class="badge">désactivé</span>{/if}
						{#if u.locked}<span class="badge">verrouillé</span>{/if}
						{#if u.totp_enabled}<span class="badge">2FA</span>{/if}
					</td>
					<td>
						<div class="row">
							{#if u.id !== session.user?.id}
								<button class="small secondary" onclick={() => resetPassword(u)}>Mot de passe</button>
							{:else}
								<a class="small" href="/compte">Mon compte</a>
							{/if}
							{#if u.locked}
								<button class="small secondary" onclick={() => act(api.post(`/users/${u.id}/unlock`), 'Compte déverrouillé.')}
									>Déverrouiller</button
								>
							{/if}
							{#if u.totp_enabled && u.id !== session.user?.id}
								<button class="small secondary" onclick={() => resetTotp(u)}>Retirer la 2FA</button>
							{/if}
							{#if u.id !== session.user?.id}
								<button class="small danger" onclick={() => toggleDisabled(u)}>
									{u.disabled ? 'Réactiver' : 'Désactiver'}
								</button>
							{/if}
						</div>
					</td>
				</tr>
			{/each}
		</tbody>
	</table>
</div>

<style>
	.head {
		justify-content: space-between;
		margin-bottom: 0.5rem;
	}

	.head h1 {
		margin: 0;
	}

	.grid {
		display: grid;
		grid-template-columns: repeat(auto-fit, minmax(14rem, 1fr));
		gap: 0 1rem;
		align-items: end;
	}

	td select {
		width: auto;
		margin: 0;
	}

	tr.disabled td {
		opacity: 0.6;
	}
</style>
