from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..models.lockout_kind import LockoutKind
from ..types import UNSET, Unset
from typing import cast






T = TypeVar("T", bound="PageLockoutViewDataItem")



@_attrs_define
class PageLockoutViewDataItem:
    """ A web sign-in lockout as kept.

        Attributes:
            id (str): `lockout-<n>`.
            kind (LockoutKind): What a web sign-in lockout locked.
            source_ips (list[str]): The addresses the failures came from, most recent last.
            usernames (list[str]): For an address, the names it tried.
            attempts (int):
            locked_at (str):
            running (bool): Running now: not run out and not lifted.
            tenant_id (None | str | Unset):
            user_id (None | str | Unset):
            username (None | str | Unset): The name locked (accounts and unknown names).
            locked_until (None | str | Unset): None: until someone unlocks it (a PIN policy's `lockout_secs` of 0).
            secs_left (int | None | Unset): Seconds left, for a lockout running now with an end.
            unlocked_at (None | str | Unset):
            unlocked_by (None | str | Unset):
            site_id (None | str | Unset): The site it happened at, for one shipped up its link.
     """

    id: str
    kind: LockoutKind
    source_ips: list[str]
    usernames: list[str]
    attempts: int
    locked_at: str
    running: bool
    tenant_id: None | str | Unset = UNSET
    user_id: None | str | Unset = UNSET
    username: None | str | Unset = UNSET
    locked_until: None | str | Unset = UNSET
    secs_left: int | None | Unset = UNSET
    unlocked_at: None | str | Unset = UNSET
    unlocked_by: None | str | Unset = UNSET
    site_id: None | str | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        id = self.id

        kind = self.kind.value

        source_ips = self.source_ips



        usernames = self.usernames



        attempts = self.attempts

        locked_at = self.locked_at

        running = self.running

        tenant_id: None | str | Unset
        if isinstance(self.tenant_id, Unset):
            tenant_id = UNSET
        else:
            tenant_id = self.tenant_id

        user_id: None | str | Unset
        if isinstance(self.user_id, Unset):
            user_id = UNSET
        else:
            user_id = self.user_id

        username: None | str | Unset
        if isinstance(self.username, Unset):
            username = UNSET
        else:
            username = self.username

        locked_until: None | str | Unset
        if isinstance(self.locked_until, Unset):
            locked_until = UNSET
        else:
            locked_until = self.locked_until

        secs_left: int | None | Unset
        if isinstance(self.secs_left, Unset):
            secs_left = UNSET
        else:
            secs_left = self.secs_left

        unlocked_at: None | str | Unset
        if isinstance(self.unlocked_at, Unset):
            unlocked_at = UNSET
        else:
            unlocked_at = self.unlocked_at

        unlocked_by: None | str | Unset
        if isinstance(self.unlocked_by, Unset):
            unlocked_by = UNSET
        else:
            unlocked_by = self.unlocked_by

        site_id: None | str | Unset
        if isinstance(self.site_id, Unset):
            site_id = UNSET
        else:
            site_id = self.site_id


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "id": id,
            "kind": kind,
            "source_ips": source_ips,
            "usernames": usernames,
            "attempts": attempts,
            "locked_at": locked_at,
            "running": running,
        })
        if tenant_id is not UNSET:
            field_dict["tenant_id"] = tenant_id
        if user_id is not UNSET:
            field_dict["user_id"] = user_id
        if username is not UNSET:
            field_dict["username"] = username
        if locked_until is not UNSET:
            field_dict["locked_until"] = locked_until
        if secs_left is not UNSET:
            field_dict["secs_left"] = secs_left
        if unlocked_at is not UNSET:
            field_dict["unlocked_at"] = unlocked_at
        if unlocked_by is not UNSET:
            field_dict["unlocked_by"] = unlocked_by
        if site_id is not UNSET:
            field_dict["site_id"] = site_id

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        id = d.pop("id")

        kind = LockoutKind(d.pop("kind"))




        source_ips = cast(list[str], d.pop("source_ips"))


        usernames = cast(list[str], d.pop("usernames"))


        attempts = d.pop("attempts")

        locked_at = d.pop("locked_at")

        running = d.pop("running")

        def _parse_tenant_id(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        tenant_id = _parse_tenant_id(d.pop("tenant_id", UNSET))


        def _parse_user_id(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        user_id = _parse_user_id(d.pop("user_id", UNSET))


        def _parse_username(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        username = _parse_username(d.pop("username", UNSET))


        def _parse_locked_until(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        locked_until = _parse_locked_until(d.pop("locked_until", UNSET))


        def _parse_secs_left(data: object) -> int | None | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(int | None | Unset, data)

        secs_left = _parse_secs_left(d.pop("secs_left", UNSET))


        def _parse_unlocked_at(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        unlocked_at = _parse_unlocked_at(d.pop("unlocked_at", UNSET))


        def _parse_unlocked_by(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        unlocked_by = _parse_unlocked_by(d.pop("unlocked_by", UNSET))


        def _parse_site_id(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        site_id = _parse_site_id(d.pop("site_id", UNSET))


        page_lockout_view_data_item = cls(
            id=id,
            kind=kind,
            source_ips=source_ips,
            usernames=usernames,
            attempts=attempts,
            locked_at=locked_at,
            running=running,
            tenant_id=tenant_id,
            user_id=user_id,
            username=username,
            locked_until=locked_until,
            secs_left=secs_left,
            unlocked_at=unlocked_at,
            unlocked_by=unlocked_by,
            site_id=site_id,
        )


        page_lockout_view_data_item.additional_properties = d
        return page_lockout_view_data_item

    @property
    def additional_keys(self) -> list[str]:
        return list(self.additional_properties.keys())

    def __getitem__(self, key: str) -> Any:
        return self.additional_properties[key]

    def __setitem__(self, key: str, value: Any) -> None:
        self.additional_properties[key] = value

    def __delitem__(self, key: str) -> None:
        del self.additional_properties[key]

    def __contains__(self, key: str) -> bool:
        return key in self.additional_properties
