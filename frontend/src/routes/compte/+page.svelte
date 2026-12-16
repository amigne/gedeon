<script lang="ts">
	import {
		ApiError,
		api,
		formatDate,
		roleLabels,
		session,
		type SessionInfo,
		type TotpSetup
	} from '#lib';

	// --- Rappels d'échéances (F-51) ---
	type Digest = 'off' | 'daily' | 'weekly';
	let digest = $state<Digest | null>(null);
	let digestMsg = $state<{ ok: boolean; text: string } | null>(null);
	$effect(() => {
		api
			.get<{ digest: Digest }>('/account/reminders')
			.then((r) => (digest = r.digest))
			.catch((e) => (digestMsg = { ok: false, text: message(e) }));
	});
	async function saveDigest(value: Digest) {
		try {
			await api.put('/account/reminders', { digest: value });
			digest = value;
			digestMsg = { ok: true, text: 'Réglage enregistré.' };
		} catch (e) {
			digestMsg = { ok: false, text: message(e) };
		}
	}

	function message(e: unknown) {
		return e instanceof ApiError ? e.message : 'Une erreur est survenue.';
	}

	// --- Mot de passe ---
	let current = $state('');
	let next = $state('');
	let confirm = $state('');
	let pwdMsg = $state<{ ok: boolean; text: string } | null>(null);

	async function changePassword(event: SubmitEvent) {
		event.preventDefault();
		if (next !== confirm) {
			pwdMsg = { ok: false, text: 'Les deux saisies ne correspondent pas.' };
			return;
		}
		try {
			await api.post('/auth/password', { current_password: current, new_password: next });
			current = next = confirm = '';
			// Jeton de session renouvelé : nouveau jeton CSRF.
			await session.load();
			pwdMsg = { ok: true, text: 'Mot de passe modifié. Les autres appareils sont déconnectés.' };
			loadSessions();
		} catch (e) {
			pwdMsg = { ok: false, text: message(e) };
		}
	}

	// --- Double authentification ---
	let totpPassword = $state('');
	let totpDisableCode = $state('');
	let setup = $state<TotpSetup | null>(null);
	let totpCode = $state('');
	let totpMsg = $state<{ ok: boolean; text: string } | null>(null);

	async function startTotp(event: SubmitEvent) {
		event.preventDefault();
		totpMsg = null;
		try {
			setup = await api.post<TotpSetup>('/auth/totp/setup', { password: totpPassword });
			totpPassword = '';
		} catch (e) {
			totpMsg = { ok: false, text: message(e) };
		}
	}

	async function confirmTotp(event: SubmitEvent) {
		event.preventDefault();
		try {
			await api.post('/auth/totp/confirm', { code: totpCode });
			setup = null;
			totpCode = '';
			await session.load();
			totpMsg = { ok: true, text: 'Double authentification activée.' };
			loadSessions();
		} catch (e) {
			totpMsg = { ok: false, text: message(e) };
		}
	}

	async function disableTotp(event: SubmitEvent) {
		event.preventDefault();
		try {
			await api.post('/auth/totp/disable', { password: totpPassword, code: totpDisableCode });
			totpPassword = '';
			totpDisableCode = '';
			await session.load();
			totpMsg = { ok: true, text: 'Double authentification désactivée.' };
		} catch (e) {
			totpMsg = { ok: false, text: message(e) };
		}
	}

	// --- Sessions ---
	let sessions = $state<SessionInfo[]>([]);

	async function loadSessions() {
		sessions = await api.get<SessionInfo[]>('/auth/sessions');
	}

	async function closeSession(id: string) {
		await api.delete(`/auth/sessions/${id}`);
		loadSessions();
	}

	loadSessions();
</script>

<svelte:head>
	<title>Mon compte — Gedeon</title>
</svelte:head>

<h1>Mon compte</h1>

{#if session.user}
	<section class="card">
		<p>
			<strong>{session.user.display_name}</strong>
			<span class="muted">({session.user.username})</span>
			<span class="badge">{roleLabels[session.user.role]}</span>
		</p>
	</section>

	<section class="card">
		<h2>Rappels d’échéances</h2>
		<p class="muted">
			Récapitulatif par e-mail des échéances à suivre, envoyé vers 7 h. Chaque échéance n’est rappelée qu’une
			fois.
			{#if !session.user.email}<strong>Votre compte n’a pas d’adresse e-mail : aucun rappel ne vous sera envoyé.</strong
				>{/if}
		</p>
		{#if digest}
			<label
				>Fréquence
				<select value={digest} onchange={(e) => saveDigest(e.currentTarget.value as Digest)}>
					<option value="daily">Chaque jour</option>
					<option value="weekly">Chaque semaine (lundi, échéances des sept jours suivants)</option>
					<option value="off">Jamais</option>
				</select>
			</label>
		{/if}
		{#if digestMsg}<p class={digestMsg.ok ? 'success' : 'error'}>{digestMsg.text}</p>{/if}
	</section>

	<section class="card">
		<h2>Mot de passe</h2>
		<form onsubmit={changePassword}>
			<label
				>Mot de passe actuel
				<input type="password" bind:value={current} autocomplete="current-password" required />
			</label>
			<label
				>Nouveau mot de passe <span class="muted">(12 caractères minimum)</span>
				<input type="password" bind:value={next} autocomplete="new-password" minlength="12" required />
			</label>
			<label
				>Confirmation
				<input type="password" bind:value={confirm} autocomplete="new-password" required />
			</label>
			{#if pwdMsg}<p class:error={!pwdMsg.ok} class:success={pwdMsg.ok}>{pwdMsg.text}</p>{/if}
			<button type="submit">Modifier</button>
		</form>
	</section>

	<section class="card">
		<h2>Double authentification</h2>
		{#if session.user.totp_enabled}
			<p class="success">Active : un code est demandé à chaque connexion.</p>
			<form onsubmit={disableTotp} class="row">
				<input
					type="password"
					bind:value={totpPassword}
					placeholder="Mot de passe"
					autocomplete="current-password"
					required
				/>
				<input
					bind:value={totpDisableCode}
					inputmode="numeric"
					autocomplete="one-time-code"
					placeholder="Code à 6 chiffres"
					aria-label="Code de double authentification"
					required
				/>
				<button class="danger" type="submit">Désactiver</button>
			</form>
		{:else if setup}
			<p>Scannez ce code avec votre application d'authentification (Aegis, 2FAS, Google Authenticator…) :</p>
			<div class="qr">{@html setup.qr_svg}</div>
			<p class="muted">Ou saisissez la clé : <code>{setup.secret}</code></p>
			<form onsubmit={confirmTotp} class="row">
				<input
					bind:value={totpCode}
					inputmode="numeric"
					autocomplete="one-time-code"
					placeholder="Code à 6 chiffres"
					required
				/>
				<button type="submit">Activer</button>
				<button type="button" class="secondary" onclick={() => (setup = null)}>Annuler</button>
			</form>
		{:else}
			<p class="muted">Recommandée : protège le compte même si le mot de passe est découvert.</p>
			<form onsubmit={startTotp} class="row">
				<input
					type="password"
					bind:value={totpPassword}
					placeholder="Mot de passe"
					autocomplete="current-password"
					required
				/>
				<button type="submit">Configurer</button>
			</form>
		{/if}
		{#if totpMsg}<p class:error={!totpMsg.ok} class:success={totpMsg.ok}>{totpMsg.text}</p>{/if}
	</section>

	<section class="card">
		<h2>Sessions ouvertes</h2>
		<div class="table-wrap">
			<table>
				<thead><tr><th>Appareil</th><th>Adresse</th><th>Dernière activité</th><th></th></tr></thead>
				<tbody>
					{#each sessions as s (s.id)}
						<tr>
							<td>{s.user_agent ?? '—'}</td>
							<td>{s.ip ?? '—'}</td>
							<td>{formatDate(s.last_seen_at)}</td>
							<td>
								{#if s.current}
									<span class="badge">cette session</span>
								{:else}
									<button class="small danger" onclick={() => closeSession(s.id)}>Fermer</button>
								{/if}
							</td>
						</tr>
					{/each}
				</tbody>
			</table>
		</div>
	</section>
{/if}

<style>
	.row input {
		width: auto;
		flex: 1 1 12rem;
		margin-top: 0;
	}

	.qr {
		width: 220px;
		background: #fff;
		padding: 10px;
		border-radius: 6px;
	}

	.qr :global(svg) {
		width: 100%;
		height: auto;
	}

	td:first-child {
		max-width: 22rem;
		word-break: break-word;
		font-size: 0.85rem;
	}
</style>
