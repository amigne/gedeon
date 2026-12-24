/** État de la session côté navigateur. */

import { goto } from '$app/navigation';
import { applyLanguage } from './i18n';
import { ApiError, api, setCsrfToken, setUnauthorizedHandler, type Me, type User } from './api';

class SessionState {
	user = $state<User | null>(null);
	loaded = $state(false);

	/** Charge le compte courant ; `null` si non connecté. */
	async load(): Promise<User | null> {
		try {
			const me = await api.get<Me>('/auth/me');
			this.set(me);
		} catch (e) {
			if (!(e instanceof ApiError && e.status === 401)) throw e;
			this.clear();
		} finally {
			this.loaded = true;
		}
		return this.user;
	}

	set(me: Me) {
		this.user = me.user;
		setCsrfToken(me.csrf_token);
		applyLanguage(me.user.language);
	}

	clear() {
		this.user = null;
		setCsrfToken(null);
	}

	async logout() {
		try {
			await api.post('/auth/logout');
		} finally {
			this.clear();
			await goto('/connexion');
		}
	}
}

export const session = new SessionState();

setUnauthorizedHandler(() => {
	if (session.user) {
		session.clear();
		goto('/connexion');
	}
});
