from http import HTTPStatus
from typing import Any, cast
from urllib.parse import quote

import httpx

from ...client import AuthenticatedClient, Client
from ...types import Response, UNSET
from ... import errors

from ...models.error_response import ErrorResponse
from ...models.settle_input import SettleInput
from ...models.settled_view import SettledView
from typing import cast



def _get_kwargs(
    id: int,
    *,
    body: SettleInput,

) -> dict[str, Any]:
    headers: dict[str, Any] = {}


    

    

    _kwargs: dict[str, Any] = {
        "method": "post",
        "url": "/api/v1/system/settings/conflicts/{id}/settle".format(id=quote(str(id), safe=""),),
    }

    _kwargs["json"] = body.to_dict()

    headers["Content-Type"] = "application/json"

    _kwargs["headers"] = headers
    return _kwargs



def _parse_response(*, client: AuthenticatedClient | Client, response: httpx.Response) -> ErrorResponse | SettledView:
    if response.status_code == 200:
        response_200 = SettledView.from_dict(response.json())



        return response_200

    response_default = ErrorResponse.from_dict(response.json())



    return response_default



def _build_response(*, client: AuthenticatedClient | Client, response: httpx.Response) -> Response[ErrorResponse | SettledView]:
    return Response(
        status_code=HTTPStatus(response.status_code),
        content=response.content,
        headers=response.headers,
        parsed=_parse_response(client=client, response=response),
    )


def sync_detailed(
    id: int,
    *,
    client: AuthenticatedClient | Client,
    body: SettleInput,

) -> Response[ErrorResponse | SettledView]:
    """ POST /system/settings/conflicts/{id}/settle — keep the value in force,
    or set another as a change (checked as any change is).

    Args:
        id (int):
        body (SettleInput): How to settle a conflict: keep the value in force, or set one (one of
            the values seen, or any other), checked as any change is.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[ErrorResponse | SettledView]
     """


    kwargs = _get_kwargs(
        id=id,
body=body,

    )

    response = client.get_httpx_client().request(
        **kwargs,
    )

    return _build_response(client=client, response=response)

def sync(
    id: int,
    *,
    client: AuthenticatedClient | Client,
    body: SettleInput,

) -> ErrorResponse | SettledView | None:
    """ POST /system/settings/conflicts/{id}/settle — keep the value in force,
    or set another as a change (checked as any change is).

    Args:
        id (int):
        body (SettleInput): How to settle a conflict: keep the value in force, or set one (one of
            the values seen, or any other), checked as any change is.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        ErrorResponse | SettledView
     """


    return sync_detailed(
        id=id,
client=client,
body=body,

    ).parsed

async def asyncio_detailed(
    id: int,
    *,
    client: AuthenticatedClient | Client,
    body: SettleInput,

) -> Response[ErrorResponse | SettledView]:
    """ POST /system/settings/conflicts/{id}/settle — keep the value in force,
    or set another as a change (checked as any change is).

    Args:
        id (int):
        body (SettleInput): How to settle a conflict: keep the value in force, or set one (one of
            the values seen, or any other), checked as any change is.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[ErrorResponse | SettledView]
     """


    kwargs = _get_kwargs(
        id=id,
body=body,

    )

    response = await client.get_async_httpx_client().request(
        **kwargs
    )

    return _build_response(client=client, response=response)

async def asyncio(
    id: int,
    *,
    client: AuthenticatedClient | Client,
    body: SettleInput,

) -> ErrorResponse | SettledView | None:
    """ POST /system/settings/conflicts/{id}/settle — keep the value in force,
    or set another as a change (checked as any change is).

    Args:
        id (int):
        body (SettleInput): How to settle a conflict: keep the value in force, or set one (one of
            the values seen, or any other), checked as any change is.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        ErrorResponse | SettledView
     """


    return (await asyncio_detailed(
        id=id,
client=client,
body=body,

    )).parsed
