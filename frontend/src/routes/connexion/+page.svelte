<script lang="ts">
	import { goto } from '$app/navigation';
	import { ApiError, api, m, session, type Me } from '#lib';

	let username = $state('');
	let password = $state('');
	let totp = $state('');
	let needTotp = $state(false);
	let error = $state('');
	let busy = $state(false);

	// Déjà connecté : retour à l'accueil.
	$effect(() => {
		if (session.loaded && session.user) goto('/');
	});

	async function submit(event: SubmitEvent) {
		event.preventDefault();
		error = '';
		busy = true;
		try {
			const me = await api.post<Me>('/auth/login', {
				username,
				password,
				totp: needTotp ? totp : null
			});
			session.set(me);
			await goto('/');
		} catch (e) {
			if (e instanceof ApiError && e.code === 'totp_required') {
				needTotp = true;
			} else {
				error = e instanceof ApiError ? e.message : m.login_failed();
				totp = '';
			}
		} finally {
			busy = false;
		}
	}
</script>

<svelte:head>
	<title>{m.common_page_title({ page: m.login_title() })}</title>
</svelte:head>

<div class="center">
	<form class="card" onsubmit={submit}>
		<h1>Gedeon</h1>
		{#if !needTotp}
			<label>
				{m.login_username()}
				<input bind:value={username} autocomplete="username" required autocapitalize="none" />
			</label>
			<label>
				{m.common_password()}
				<input type="password" bind:value={password} autocomplete="current-password" required />
			</label>
		{:else}
			<p class="muted">{m.login_enter_code()}</p>
			<label>
				{m.login_code()}
				<!-- svelte-ignore a11y_autofocus -->
				<input
					bind:value={totp}
					inputmode="numeric"
					autocomplete="one-time-code"
					pattern="[0-9 ]*"
					maxlength="7"
					required
					autofocus
				/>
			</label>
		{/if}
		{#if error}
			<p class="error" role="alert">{error}</p>
		{/if}
		<button type="submit" disabled={busy}>{needTotp ? m.common_validate() : m.login_submit()}</button>
		{#if needTotp}
			<button
				type="button"
				class="secondary"
				onclick={() => {
					needTotp = false;
					totp = '';
					password = '';
				}}>{m.common_back()}</button
			>
		{/if}
	</form>
</div>

<style>
	.center {
		min-height: 100vh;
		display: grid;
		place-items: center;
		padding: 1rem;
	}

	form {
		width: min(22rem, 100%);
	}

	h1 {
		text-align: center;
		color: var(--accent);
	}

	button[type='submit'] {
		width: 100%;
	}

	button.secondary {
		width: 100%;
		margin-top: 0.5rem;
	}
</style>
