<script lang="ts">
	import '../app.css';
	import { afterNavigate, beforeNavigate, goto } from '$app/navigation';
	import { page } from '$app/state';
	import { api, Dialog, dialog, listQuery, m, saved, session, type Version } from '#lib';
	import type { LayoutProps } from './$types';

	let { children }: LayoutProps = $props();

	const publicPaths = ['/connexion'];
	let isPublic = $derived(publicPaths.includes(page.url.pathname));

	// Au démarrage : récupère la session, sinon redirige vers la connexion.
	$effect(() => {
		if (session.loaded) return;
		session.load().then((user) => {
			if (!user && !publicPaths.includes(page.url.pathname)) goto('/connexion');
		});
	});

	// Recherches enregistrées de l'utilisateur connecté (épinglées dans le menu).
	$effect(() => {
		if (session.user) saved.load(true).catch(() => {});
		else saved.reset();
	});
	// A dialog belongs to the page that opened it: leaving the page cancels it.
	beforeNavigate(() => dialog.close(null));

	// On a narrow screen, the entries are in a menu (#364). It closes after a choice, with Escape
	// and with a tap outside.
	let menuOpen = $state(false);
	let headerEl = $state<HTMLElement>();
	let menuButton = $state<HTMLButtonElement>();
	afterNavigate(() => (menuOpen = false));
	function menuKey(e: KeyboardEvent) {
		if (!menuOpen || e.key !== 'Escape') return;
		menuOpen = false;
		menuButton?.focus();
	}
	function menuOutside(e: PointerEvent) {
		if (menuOpen && !headerEl?.contains(e.target as Node)) menuOpen = false;
	}
	/** The link of the current page has no navigation to close the menu. */
	function menuChoice(e: MouseEvent) {
		if ((e.target as Element).closest('a')) menuOpen = false;
	}

	let path = $derived(page.url.pathname);
	let currentList = $derived(page.url.pathname === '/documents' ? listQuery(page.url.searchParams) : null);

	// Pied de page : version du serveur, lue une fois par chargement de l'application (et
	// jamais avant la connexion). En cas d'échec, le numéro manque, sans message d'erreur.
	const REPO = 'https://github.com/amigne/gedeon';
	let version = $state('');
	let versionAsked = false;
	$effect(() => {
		if (!session.user || versionAsked) return;
		versionAsked = true;
		api
			.get<Version>('/version')
			.then((v) => (version = v.version))
			.catch(() => {});
	});

	// Accès direct à une page protégée après déconnexion.
	$effect(() => {
		if (session.loaded && !session.user && !isPublic) goto('/connexion');
	});
</script>

<svelte:window onkeydown={menuKey} onpointerdown={menuOutside} />

<svelte:head>
	<link rel="icon" href="/favicon.svg" />
</svelte:head>

{#snippet entry(href: string, label: string, active: boolean, pinned = false)}
	<a {href} class:active class:pinned aria-current={active ? 'page' : undefined} title={pinned ? m.nav_saved_search() : undefined}
		>{label}</a
	>
{/snippet}

{#if isPublic}
	{@render children()}
{:else if session.user}
	<div class="page">
		<header bind:this={headerEl} class:open={menuOpen}>
			<nav>
				<a class="brand" href="/">Gedeon</a>
				<button
					bind:this={menuButton}
					type="button"
					class="secondary menu-button"
					aria-expanded={menuOpen}
					aria-controls="menu-pages menu-user"
					onclick={() => (menuOpen = !menuOpen)}><span class="bars" aria-hidden="true"></span>{m.nav_menu()}</button
				>
				<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
				<div class="entries" id="menu-pages" onclick={menuChoice}>
					{@render entry('/documents', m.common_documents(), path.startsWith('/documents'))}
					{@render entry('/dossiers', m.common_folders(), path.startsWith('/dossiers'))}
					{#each saved.pinned as s (s.id)}
						{@render entry(`/documents?${s.query}`, s.name, currentList === s.query, true)}
					{/each}
					{#if session.user.role !== 'reader'}
						{@render entry('/parametres', m.nav_settings(), path.startsWith('/parametres'))}
					{/if}
					{#if session.user.role === 'admin'}
						{@render entry('/admin/utilisateurs', m.nav_users(), path.startsWith('/admin/utilisateurs'))}
						{@render entry('/admin/journal', m.nav_audit(), path.startsWith('/admin/journal'))}
					{/if}
				</div>
			</nav>
			<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
			<div class="user" id="menu-user" onclick={menuChoice}>
				{@render entry('/compte', session.user.display_name, path === '/compte')}
				<button class="secondary small" onclick={() => session.logout()}>{m.nav_logout()}</button>
			</div>
		</header>
		<main>
			{@render children()}
		</main>
		<footer class="muted small">
			<a href="{REPO}/blob/master/CHANGELOG.md" target="_blank" rel="noopener noreferrer" title={m.nav_changelog()}
				>Gedeon{version ? ` ${version}` : ''}</a
			>
			<a href={REPO} target="_blank" rel="noopener noreferrer">{m.nav_source_code()}</a>
			<a href="{REPO}/blob/master/LICENSE" target="_blank" rel="noopener noreferrer" title={m.nav_licence()}>AGPL-3.0</a>
		</footer>
	</div>
	<Dialog />
{:else}
	<p class="loading muted">{m.common_loading()}</p>
{/if}

<style>
	header {
		display: flex;
		justify-content: space-between;
		align-items: center;
		gap: 1rem;
		flex-wrap: wrap;
		padding: 0.6rem 1.25rem;
		background: var(--surface);
		border-bottom: 1px solid var(--border);
	}

	nav,
	.entries,
	.user {
		display: flex;
		align-items: center;
		flex-wrap: wrap;
		gap: 0.25rem 1rem;
		min-width: 0;
	}
	nav a,
	.user a {
		overflow-wrap: anywhere;
	}
	.menu-button {
		display: none;
	}

	nav a,
	.user a {
		color: var(--muted);
		text-decoration: none;
	}

	nav a.pinned::before {
		content: '⌕ ';
		opacity: 0.7;
	}
	nav a.active,
	.user a.active,
	nav a:hover,
	.user a:hover {
		color: var(--text);
	}

	.brand {
		font-weight: 700;
		color: var(--accent) !important;
		margin-right: 0.5rem;
	}

	/* Narrow screen: one line with the menu button, the entries unfold below it. */
	@media (max-width: 700px) {
		header {
			padding: 0.4rem 1rem;
		}
		nav {
			flex: 1 0 100%;
			gap: 0 1rem;
		}
		.menu-button {
			display: inline-flex;
			align-items: center;
			gap: 0.5rem;
			min-height: 2.75rem;
			margin-left: auto;
		}
		.brand {
			padding: 0.6rem 0;
		}
		.bars {
			width: 1rem;
			height: 0.7rem;
			border-block: 2px solid currentColor;
			background: linear-gradient(currentColor, currentColor) center / 100% 2px no-repeat;
		}
		.entries,
		.user {
			display: none;
		}
		.open .entries,
		.open .user {
			display: flex;
			flex: 1 0 100%;
			flex-direction: column;
			align-items: stretch;
			gap: 0;
		}
		.open .user {
			padding: 0.4rem 0;
			border-top: 1px solid var(--border);
		}
		.entries {
			margin-top: 0.4rem;
		}
		.entries a,
		.user a {
			padding: 0.65rem 0.75rem;
			border-left: 3px solid transparent;
		}
		.entries a.active,
		.user a.active {
			border-left-color: var(--accent);
			font-weight: 600;
		}
		.user button {
			min-height: 2.75rem;
			margin-top: 0.4rem;
		}
	}

	/* Pied de page en bas de la fenêtre même si la page est courte, sans être fixe. */
	.page {
		display: flex;
		flex-direction: column;
		min-height: 100vh;
		min-height: 100dvh;
	}
	footer {
		display: flex;
		justify-content: center;
		flex-wrap: wrap;
		gap: 0.25rem 1.25rem;
		padding: 0.75rem 1rem;
	}
	footer a {
		color: inherit;
		text-decoration: none;
	}
	footer a:hover,
	footer a:focus-visible {
		color: var(--text);
		text-decoration: underline;
	}

	main {
		flex: 1;
		width: 100%;
		max-width: 80rem;
		margin: 1.5rem auto;
		padding: 0 1rem;
	}

	.loading {
		text-align: center;
		margin-top: 4rem;
	}
</style>
