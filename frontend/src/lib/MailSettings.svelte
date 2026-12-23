<script lang="ts">
	// Envoi d'e-mails : serveur SMTP et e-mail de test (administrateurs).
	import { api, errorMessage } from './api';
	import { formatDate, m } from './i18n';

	type TlsMode = 'implicit' | 'starttls';
	interface Settings {
		configured: boolean;
		host: string;
		port: number;
		tls: TlsMode;
		from_address: string;
		from_name: string;
		username: string;
		has_password: boolean;
		max_total_mb: number;
		updated_at: string | null;
	}

	let data = $state<Settings | null>(null);
	let form = $state({
		host: '',
		port: 465,
		tls: 'implicit' as TlsMode,
		from_address: '',
		from_name: '',
		username: '',
		password: '',
		max_total_mb: 15
	});
	let testTo = $state('');
	let error = $state('');
	let notice = $state('');
	let busy = $state(false);

	function fill(s: Settings) {
		data = s;
		form = {
			host: s.host,
			port: s.port,
			tls: s.tls,
			from_address: s.from_address,
			from_name: s.from_name,
			username: s.username,
			password: '',
			max_total_mb: s.max_total_mb
		};
	}

	$effect(() => {
		api
			.get<Settings>('/settings/smtp')
			.then(fill)
			.catch((e) => (error = errorMessage(e)));
	});

	// Le mot de passe enregistré n'est gardé que pour le même serveur et le même identifiant.
	let keepPassword = $derived(
		!!data?.has_password &&
			form.host.trim().toLowerCase() === data.host &&
			Number(form.port) === data.port &&
			form.username.trim() === data.username
	);

	// Port usuel du mode choisi, tant que l'administrateur n'en a pas saisi un autre.
	function setTls(mode: TlsMode) {
		if (form.port === 465 || form.port === 587) form.port = mode === 'implicit' ? 465 : 587;
		form.tls = mode;
	}

	async function save(e: SubmitEvent) {
		e.preventDefault();
		error = '';
		notice = '';
		busy = true;
		try {
			const body: Record<string, unknown> = { ...form, port: Number(form.port), max_total_mb: Number(form.max_total_mb) };
			if (!form.password) delete body.password;
			fill(await api.put<Settings>('/settings/smtp', body));
			notice = m.mail_saved();
		} catch (e) {
			error = errorMessage(e);
		} finally {
			busy = false;
		}
	}

	async function test() {
		error = '';
		notice = '';
		busy = true;
		try {
			const r = await api.post<{ recipients: string[] }>('/settings/smtp/test', testTo.trim() ? { to: testTo.trim() } : {});
			notice = m.mail_test_sent({ recipients: r.recipients.join(', ') });
		} catch (e) {
			error = errorMessage(e);
		} finally {
			busy = false;
		}
	}
</script>

{#if error}<p class="error">{error}</p>{/if}
{#if notice}<p class="success">{notice}</p>{/if}

{#if data}
	<form class="card" onsubmit={save}>
		<h2>{m.mail_server_title()}</h2>
		<p class="muted small">
			{m.mail_server_help()}
		</p>
		<div class="grid2">
			<label>{m.mail_server()} <input bind:value={form.host} required maxlength="253" placeholder={m.mail_host_placeholder()} /></label>
			<label>{m.mail_port()} <input type="number" min="1" max="65535" bind:value={form.port} required /></label>
		</div>
		<fieldset>
			<legend>{m.mail_encryption()}</legend>
			<label class="inline"
				><input type="radio" name="tls" checked={form.tls === 'implicit'} onchange={() => setTls('implicit')} /> {m.mail_tls_implicit()}</label
			>
			<label class="inline"
				><input type="radio" name="tls" checked={form.tls === 'starttls'} onchange={() => setTls('starttls')} /> {m.mail_tls_starttls()}</label
			>
		</fieldset>
		<div class="grid2">
			<label
				>{m.mail_from_address()}
				<input type="email" bind:value={form.from_address} required maxlength="254" placeholder={m.mail_from_placeholder()} />
			</label>
			<label>{m.mail_from_name()} <input bind:value={form.from_name} maxlength="100" placeholder="Gedeon" /></label>
		</div>
		<div class="grid2">
			<label
				>{m.mail_username()}
				<input bind:value={form.username} maxlength="200" autocomplete="off" />
			</label>
			<label
				>{m.common_password()} {keepPassword ? m.mail_password_keep() : ''}
				<input
					type="password"
					bind:value={form.password}
					required={!!form.username && !keepPassword}
					disabled={!form.username}
					maxlength="1000"
					autocomplete="new-password"
					placeholder={keepPassword ? '••••••••' : m.mail_password_placeholder()}
				/>
			</label>
		</div>
		<label
			>{m.mail_max_size()}
			<input type="number" min="1" max="50" bind:value={form.max_total_mb} required />
		</label>
		<p class="muted small">
			{m.mail_size_help()}
			{#if data.updated_at}{m.mail_updated({ date: formatDate(data.updated_at) })}{/if}
		</p>
		<div class="row">
			<button disabled={busy}>{m.common_save()}</button>
		</div>
	</form>

	<div class="card">
		<h2>{m.mail_test_title()}</h2>
		{#if !data.configured}
			<p class="muted">{m.mail_test_unconfigured()}</p>
		{:else}
			<div class="row">
				<input
					type="email"
					bind:value={testTo}
					maxlength="254"
					placeholder={m.mail_test_placeholder()}
					aria-label={m.mail_test_recipient()}
				/>
				<button class="secondary" disabled={busy} onclick={test}>{m.mail_test_send()}</button>
			</div>
		{/if}
	</div>
{/if}

<style>
	.small {
		font-size: 0.85rem;
	}
	fieldset {
		border: none;
		padding: 0;
		margin: 0 0 0.75rem;
		display: flex;
		flex-wrap: wrap;
		gap: 0.5rem 1.5rem;
	}
	legend {
		padding: 0;
		margin-bottom: 0.3rem;
	}
	.inline {
		display: inline-flex;
		align-items: center;
		gap: 0.4rem;
		font-weight: normal;
	}
	.row input {
		flex: 1;
		min-width: 14rem;
	}
</style>
