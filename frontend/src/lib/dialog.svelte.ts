/** Boîtes de dialogue de l'application (remplacent confirm() et prompt()). */

export interface DialogOptions {
	title: string;
	message?: string;
	confirmLabel?: string;
	cancelLabel?: string;
	/** Action destructrice : bouton de confirmation en rouge. */
	danger?: boolean;
	/** Présent : la boîte demande une saisie. */
	input?: {
		label: string;
		value?: string;
		type?: 'text' | 'password';
		placeholder?: string;
		minlength?: number;
		maxlength?: number;
		autocomplete?: AutoFill;
	};
}

interface Pending extends DialogOptions {
	resolve: (value: string | null) => void;
}

class DialogState {
	current = $state<Pending | null>(null);

	open(options: DialogOptions): Promise<string | null> {
		// Une seule boîte à la fois : la précédente est annulée.
		this.current?.resolve(null);
		return new Promise((resolve) => {
			this.current = { ...options, resolve };
		});
	}

	close(value: string | null) {
		const c = this.current;
		this.current = null;
		c?.resolve(value);
	}
}

export const dialog = new DialogState();

/** Demande une confirmation ; vrai si l'utilisateur valide. */
export async function ask(options: Omit<DialogOptions, 'input'>): Promise<boolean> {
	return (await dialog.open(options)) !== null;
}

/** Demande une saisie ; `null` si l'utilisateur annule. */
export function askText(
	options: DialogOptions & { input: NonNullable<DialogOptions['input']> }
): Promise<string | null> {
	return dialog.open(options);
}
