<script lang="ts">
	import {
		ApiError,
		api,
		applyLanguage,
		formatDate,
		m,
		roleLabels,
		session,
		type SessionInfo,
		type TotpSetup
	} from '#lib';

	// --- Langue de l'interface (issue #138) ---
	let languageMsg = $state('');
	async function saveLanguage(value: string) {
		languageMsg = '';
		try {
			await api.put('/auth/language', { language: value || null });
			if (session.user) session.user.language = value || null;
			applyLanguage(value || null);
		} catch (e) {
			languageMsg = message(e);
		}
	}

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
			digestMsg = { ok: true, text: m.common_saved_setting() };
		} catch (e) {
			digestMsg = { ok: false, text: message(e) };
		}
	}

	function message(e: unknown) {
		return e instanceof ApiError ? e.message : m.common_error_generic();
	}

	// --- Mot de passe ---
	let current = $state('');
	let next = $state('');
	let confirm = $state('');
	let pwdMsg = $state<{ ok: boolean; text: string } | null>(null);

	async function changePassword(event: SubmitEvent) {
		event.preventDefault();
		if (next !== confirm) {
			pwdMsg = { ok: false, text: m.account_password_mismatch() };
			return;
		}
		try {
			await api.post('/auth/password', { current_password: current, new_password: next });
			current = next = confirm = '';
			// Jeton de session renouvelé : nouveau jeton CSRF.
			await session.load();
			pwdMsg = { ok: true, text: m.account_password_changed() };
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
			totpMsg = { ok: true, text: m.account_totp_on() };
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
			totpMsg = { ok: true, text: m.account_totp_off() };
		} catch (e) {
			totpMsg = { ok: false, text: message(e) };
		}
	}

	// --- Sessions ---
	let sessions = $state<SessionInfo[]>([]);
	let sessionsError = $state('');

	async function loadSessions() {
		try {
			sessions = await api.get<SessionInfo[]>('/auth/sessions');
		} catch (e) {
			sessionsError = message(e);
		}
	}

	async function closeSession(id: string) {
		sessionsError = '';
		try {
			await api.delete(`/auth/sessions/${id}`);
		} catch (e) {
			sessionsError = message(e);
		}
		loadSessions();
	}

	loadSessions();
</script>

<svelte:head>
	<title>{m.common_page_title({ page: m.account_title() })}</title>
</svelte:head>

<h1>{m.account_title()}</h1>

{#if session.user}
	<section class="card">
		<p>
			<strong>{session.user.display_name}</strong>
			<span class="muted">({session.user.username})</span>
			<span class="badge">{roleLabels[session.user.role]}</span>
		</p>
	</section>

	<section class="card">
		<h2>{m.account_language()}</h2>
		<p class="muted">{m.account_language_help()}</p>
		<label
			>{m.account_language()}
			<select value={session.user.language ?? ''} onchange={(e) => saveLanguage(e.currentTarget.value)}>
				<option value="">{m.account_language_browser()}</option>
				<!-- Chaque langue sous son propre nom. -->
				<option value="fr" lang="fr">{'Français' /* texte-ok */}</option>
				<option value="en" lang="en">{'English' /* texte-ok */}</option>
			</select>
		</label>
		{#if languageMsg}<p class="error">{languageMsg}</p>{/if}
	</section>

	<section class="card">
		<h2>{m.account_reminders()}</h2>
		<p class="muted">
			{m.account_reminders_help()}
			{#if !session.user.email}<strong>{m.account_no_email()}</strong
				>{/if}
		</p>
		{#if digest}
			<label
				>{m.account_frequency()}
				<select value={digest} onchange={(e) => saveDigest(e.currentTarget.value as Digest)}>
					<option value="daily">{m.account_daily()}</option>
					<option value="weekly">{m.account_weekly()}</option>
					<option value="off">{m.account_never()}</option>
				</select>
			</label>
		{/if}
		{#if digestMsg}<p class={digestMsg.ok ? 'success' : 'error'}>{digestMsg.text}</p>{/if}
	</section>

	<section class="card">
		<h2>{m.common_password()}</h2>
		<form onsubmit={changePassword}>
			<label
				>{m.account_password_current()}
				<input type="password" bind:value={current} autocomplete="current-password" required />
			</label>
			<label
				>{m.account_password_new()} <span class="muted">{m.account_password_min()}</span>
				<input type="password" bind:value={next} autocomplete="new-password" minlength="12" required />
			</label>
			<label
				>{m.account_password_confirm()}
				<input type="password" bind:value={confirm} autocomplete="new-password" required />
			</label>
			{#if pwdMsg}<p class:error={!pwdMsg.ok} class:success={pwdMsg.ok}>{pwdMsg.text}</p>{/if}
			<button type="submit">{m.account_password_submit()}</button>
		</form>
	</section>

	<section class="card">
		<h2>{m.account_totp()}</h2>
		{#if session.user.totp_enabled}
			<p class="success">{m.account_totp_active()}</p>
			<form onsubmit={disableTotp} class="row">
				<input
					type="password"
					bind:value={totpPassword}
					placeholder={m.common_password()}
					autocomplete="current-password"
					required
				/>
				<input
					bind:value={totpDisableCode}
					inputmode="numeric"
					autocomplete="one-time-code"
					placeholder={m.login_code()}
					aria-label={m.account_totp_code_label()}
					required
				/>
				<button class="danger" type="submit">{m.common_deactivate()}</button>
			</form>
		{:else if setup}
			<p>{m.account_totp_scan()}</p>
			<!-- SVG drawn by the server (qrcode crate), without any text from the user. -->
			<!-- eslint-disable-next-line svelte/no-at-html-tags -->
			<div class="qr">{@html setup.qr_svg}</div>
			<p class="muted">{m.account_totp_key()} <code>{setup.secret}</code></p>
			<form onsubmit={confirmTotp} class="row">
				<input
					bind:value={totpCode}
					inputmode="numeric"
					autocomplete="one-time-code"
					placeholder={m.login_code()}
					required
				/>
				<button type="submit">{m.common_activate()}</button>
				<button type="button" class="secondary" onclick={() => (setup = null)}>{m.common_cancel()}</button>
			</form>
		{:else}
			<p class="muted">{m.account_totp_recommended()}</p>
			<form onsubmit={startTotp} class="row">
				<input
					type="password"
					bind:value={totpPassword}
					placeholder={m.common_password()}
					autocomplete="current-password"
					required
				/>
				<button type="submit">{m.account_totp_configure()}</button>
			</form>
		{/if}
		{#if totpMsg}<p class:error={!totpMsg.ok} class:success={totpMsg.ok}>{totpMsg.text}</p>{/if}
	</section>

	<section class="card">
		<h2>{m.account_sessions()}</h2>
		{#if sessionsError}<p class="error" role="alert">{sessionsError}</p>{/if}
		<div class="table-wrap">
			<table>
				<thead><tr><th>{m.account_device()}</th><th>{m.account_address()}</th><th>{m.account_last_seen()}</th><th></th></tr></thead>
				<tbody>
					{#each sessions as s (s.id)}
						<tr>
							<td>{s.user_agent ?? '—'}</td>
							<td>{s.ip ?? '—'}</td>
							<td>{formatDate(s.last_seen_at)}</td>
							<td>
								{#if s.current}
									<span class="badge">{m.account_this_session()}</span>
								{:else}
									<button class="small danger" onclick={() => closeSession(s.id)}>{m.common_close()}</button>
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
