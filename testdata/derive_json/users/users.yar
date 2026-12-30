package users

import "std/json"

@derive(json)
pub struct User {
    pub name str
    pub age i32
}
