import { CONTACTS } from "@/content"

/** Everything the app ever contacts, each line of it something its code does. */
export function Contacts() {
  return (
    <section
      id="privacy"
      aria-labelledby="contacts-title"
      className="wrap pt-20 md:pt-25"
    >
      <h2 id="contacts-title" className="title">
        It knows your data. We don't.
      </h2>
      <p className="mt-5 max-w-[39rem] text-lg text-pretty text-mute md:text-xl">
        No account and no telemetry. Passwords stay in your system's keychain.
        These four are everything the app ever contacts.
      </p>
      <ul className="mt-10 border-b">
        {CONTACTS.map((contact) => (
          <li
            key={contact.name}
            className="grid gap-x-8 gap-y-1.5 border-t py-6 text-[1.0625rem] md:grid-cols-3"
          >
            <h3 className="text-[1.375rem] leading-snug font-semibold tracking-[-0.02em]">
              {contact.name}
            </h3>
            <p>{contact.what}</p>
            <p className="text-mute">{contact.when}</p>
          </li>
        ))}
      </ul>
    </section>
  )
}
