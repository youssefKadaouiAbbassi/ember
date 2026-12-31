# Code signing and privacy

[Back to the README](../README.md)

## Code signing policy

Free code signing provided by [SignPath.io](https://about.signpath.io), certificate by
[SignPath Foundation](https://signpath.org).

This is being prepared and not active yet: up to now no release is signed, and Windows warns before it opens the setup.
Once it is active, this page says from which version on.

- **What is signed:** `ember.exe` and `ember-setup.exe`, built by
  [GitHub's machines](https://github.com/youssefKadaouiAbbassi/ember/actions/workflows/build.yml) from the source in this
  repository. The engines that ember downloads, llama.cpp and FLYX, are other people's programs and are not signed by ember.
- **Committers and reviewers:** [youssefKadaouiAbbassi](https://github.com/youssefKadaouiAbbassi). Changes from anybody
  else are reviewed before they go in.
- **Approvers:** [youssefKadaouiAbbassi](https://github.com/youssefKadaouiAbbassi). Every release is approved by hand.

- **Updates:** ember installs an update of itself only when it is signed with a second key, which is not on GitHub
  ([`minisign.pub`](../minisign.pub) is its public half). To check a download by hand:
  `minisign -V -p minisign.pub -m checksums.txt -x checksums.txt.minisig`, then `sha256sum --check checksums.txt`.

## Privacy policy

ember has no account, no statistics and no server of its own. Models run on your computer, and what you write to them stays
there. ember talks to these places:

| Where | When | What it sends |
| --- | --- | --- |
| GitHub | When the window opens and every six hours while it is open: is there a newer ember or engine? Also when you update, or start a model for the first time | The question, and the name "ember". Your `GITHUB_TOKEN` or `GH_TOKEN`, if you set that variable |
| Hugging Face | When you look for a model, download one or look for a better drafter, paste a link to a model, or open the "..." menu of a downloaded model that has no image reader or no drafter yet | The words you search for and the model's name. Your `HF_TOKEN`, if you set that variable |

Like every website, both see your internet address. Their own rules apply: [GitHub](https://docs.github.com/site-policy/privacy-policies/github-general-privacy-statement),
[Hugging Face](https://huggingface.co/privacy).

When you open the page "Add a model", or come back to it, ember reads the clipboard to see whether it holds a link to a model
on Hugging Face. Such a link is looked up there at once. Anything else is ignored and goes nowhere.

The running model answers on your own computer only (`127.0.0.1`).
