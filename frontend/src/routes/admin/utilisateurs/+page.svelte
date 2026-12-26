<script lang="ts">
	import { ApiError, api, ask, askText, m, roleLabels, session, type Role, type User } from '#lib';

	let users = $state<User[]>([]);
	let error = $state('');
	let notice = $state('');

	function fail(e: unknown) {
		notice = '';
		error = e instanceof ApiError ? e.message : m.common_error_generic();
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
			notice = m.users_created({ name: form.username });
			form = { username: '', display_name: '', email: '', role: 'reader', password: '' };
			creating = false;
			load();
		} catch (e) {
			fail(e);
		}
	}

	async function act(promise: Promise<unknown>, text: string): Promise<boolean> {
		error = '';
		try {
			await promise;
			notice = text;
			load();
			return true;
		} catch (e) {
			fail(e);
			return false;
		}
	}

	async function setRole(u: User, select: HTMLSelectElement) {
		const role = select.value as Role;
		const done = await act(api.patch(`/users/${u.id}`, { role }), m.users_role_changed({ name: u.display_name }));
		// Refused: the list shows the actual role again.
		if (!done) select.value = u.role;
	}

	function toggleDisabled(u: User) {
		act(
			api.patch(`/users/${u.id}`, { disabled: !u.disabled }),
			u.disabled
				? m.users_enabled({ name: u.display_name })
				: m.users_disabled({ name: u.display_name })
		);
	}

	async function resetPassword(u: User) {
		const pwd = await askText({
			title: m.users_password_title({ name: u.display_name }),
			message: m.users_password_message(),
			input: {
				label: m.users_password_label(),
				type: 'password',
				minlength: 12,
				maxlength: 256,
				autocomplete: 'new-password'
			},
			confirmLabel: m.users_password_reset()
		});
		if (pwd) act(api.post(`/users/${u.id}/password`, { new_password: pwd }), m.users_password_done());
	}

	async function resetTotp(u: User) {
		const ok = await ask({
			title: m.users_totp_title(),
			message: m.users_totp_message({ name: u.display_name }),
			confirmLabel: m.common_deactivate(),
			danger: true
		});
		if (ok) act(api.delete(`/users/${u.id}/totp`), m.account_totp_off());
	}

	load();
</script>

<svelte:head>
	<title>{m.common_page_title({ page: m.nav_users() })}</title>
</svelte:head>

<div class="row head">
	<h1>{m.nav_users()}</h1>
	<button onclick={() => (creating = !creating)}>{creating ? m.common_cancel() : m.users_new()}</button>
</div>

{#if error}<p class="error" role="alert">{error}</p>{/if}
{#if notice}<p class="success">{notice}</p>{/if}

{#if creating}
	<form class="card grid" onsubmit={create}>
		<label>{m.login_username()} <input bind:value={form.username} required autocapitalize="none" /></label>
		<label>{m.users_display_name()} <input bind:value={form.display_name} required /></label>
		<label>{m.users_email()} <span class="muted">{m.users_optional()}</span><input type="email" bind:value={form.email} /></label>
		<label
			>{m.users_role()}
			<select bind:value={form.role}>
				{#each Object.entries(roleLabels) as [value, label] (value)}
					<option {value}>{label}</option>
				{/each}
			</select>
		</label>
		<label
			>{m.users_initial_password()}
			<input type="password" bind:value={form.password} minlength="12" autocomplete="new-password" required />
		</label>
		<div><button type="submit">{m.common_create()}</button></div>
	</form>
{/if}

<div class="card table-wrap">
	<table>
		<thead>
			<tr><th>{m.users_account()}</th><th>{m.users_role()}</th><th>{m.common_status()}</th><th>{m.users_actions()}</th></tr>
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
							onchange={(e) => setRole(u, e.currentTarget)}
							aria-label={m.users_role()}
						>
							{#each Object.entries(roleLabels) as [value, label] (value)}
								<option {value}>{label}</option>
							{/each}
						</select>
					</td>
					<td>
						{#if u.disabled}<span class="badge">{m.users_badge_disabled()}</span>{/if}
						{#if u.locked}<span class="badge">{m.users_badge_locked()}</span>{/if}
						{#if u.totp_enabled}<span class="badge">{m.users_badge_totp()}</span>{/if}
					</td>
					<td>
						<div class="row">
							{#if u.id !== session.user?.id}
								<button class="small secondary" onclick={() => resetPassword(u)}>{m.common_password()}</button>
							{:else}
								<a class="small" href="/compte">{m.account_title()}</a>
							{/if}
							{#if u.locked}
								<button class="small secondary" onclick={() => act(api.post(`/users/${u.id}/unlock`), m.users_unlocked())}
									>{m.users_unlock()}</button
								>
							{/if}
							{#if u.totp_enabled && u.id !== session.user?.id}
								<button class="small secondary" onclick={() => resetTotp(u)}>{m.users_totp_remove()}</button>
							{/if}
							{#if u.id !== session.user?.id}
								<button class="small danger" onclick={() => toggleDisabled(u)}>
									{u.disabled ? m.users_enable() : m.users_disable()}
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
