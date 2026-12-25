// Tidies up contact details captured from a form before they reach the CRM.

const titleCase = (value = "") =>
  value.trim().toLowerCase().replace(/(^|[\s'-])\p{L}/gu, (c) => c.toUpperCase());

const ukPhone = (value = "") => {
  const digits = value.replace(/\D/g, "").replace(/^(0044|44|0)/, "");
  return digits.length === 10 ? `+44${digits}` : null;
};

exports.main = async (event, callback) => {
  const { firstname, lastname, email, phone } = event.inputFields;

  const outputFields = {
    firstname: titleCase(firstname),
    lastname: titleCase(lastname),
    email: email.trim().toLowerCase(),
    phone: ukPhone(phone),
  };

  console.log("Normalised contact", event.object.objectId);
  callback({ outputFields });
};
