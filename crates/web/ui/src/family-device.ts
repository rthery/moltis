// Imported first: the modules after it read what the device kept.
import { claimDevice } from "./family-drafts";
import { familyMode } from "./gon";

if (familyMode()) claimDevice();
