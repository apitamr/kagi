// The sandbox's sample shop for MongoDB.
db = db.getSiblingDB("shop");
db.customers.insertMany([
  { _id: 1, name: "Ayu Lestari", email: "ayu@example.com", city: "Jakarta", tags: ["vip"] },
  { _id: 2, name: "Budi Santoso", email: "budi@example.com", city: "Bandung" },
  { _id: 3, name: "Chloé Martin", address: { city: "Lyon", zip: "69001" } },
  { _id: 4, name: "山田 太郎", email: "taro@example.jp", city: "Tokyo" },
]);
db.orders.insertMany([
  { customer_id: 1, items: [{ product: "Kopi Gayo 250g", quantity: 2 }], total: 178000, at: new Date() },
  { customer_id: 2, items: [{ product: "Teh Melati", quantity: 5 }], total: 125002.5, at: new Date() },
]);
