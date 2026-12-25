// Sample data of the development server. Local test data only.
const catalog = db.getSiblingDB("catalog");
catalog.products.insertMany([
  { name: "Desk lamp", stock: 7, price: 39.9 },
  { name: "Notebook A5", stock: 3, price: 8.5 },
  { name: "USB-C cable", stock: 9, price: 12.0 },
]);
catalog.products.createIndex({ name: 1 });
catalog.reviews.insertOne({ product: "Desk lamp", stars: 5 });
catalog.createView("in_stock", "products", [{ $match: { stock: { $gt: 0 } } }]);
catalog.createUser({ user: "catalog_app", pwd: "catalog_app", roles: ["read"] });
