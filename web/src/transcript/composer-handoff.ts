import { createContext, useContext } from "react";

/**
 * The composer's hand of the keyboard's focus to its message box (WEB-U-273), for controls it renders that others own,
 * such as New task's chips (WEB-U-589): a control that goes while it has the focus calls it, and the box takes the focus
 * in its kept form, never on a touch screen. Outside a composer there is none.
 */
export const ComposerHandoff = createContext<(() => void) | null>(null);

export const useComposerHandoff = () => useContext(ComposerHandoff);
